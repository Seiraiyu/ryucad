//! A body's narrow gaps (ryumfg 1.B): pairs of its faces that face each
//! other across less than a limit. A mesh whose triangles' normals are known
//! within a certified turn tells most: it shows a place where two faces do,
//! or proves that they only pass each other. The kernel measures how wide a
//! gap is, and the few pairs the mesh can't tell.

use crate::doc::id::Id;
use crate::error::Result;
use crate::mfg::corners::Seen;
use crate::mfg::facts::{At, CHORD, TURN, array};
use rayon::prelude::*;
use ryukei::geom::{Box3, Point2, Point3, Rigid, Surface, Vector3};
use ryukei::intersect::{Place, face_box, point_in_face};
use ryukei::interval::Interval;
use ryukei::measure::{DistanceOptions, Entity, MeshTree, Value, distance_with};
use ryukei::mesh::{BodyMesh, FaceMesh};
use ryukei::tol::{ANGULAR_RESOLUTION, LINEAR_RESOLUTION};
use ryukei::topo::{Body, EdgeId, FaceId, Sense, VertexId};
use ryumfg::{Gap, Gaps, Unsure};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};

/// Two sides face each other when their outward normals are at least 120
/// degrees apart, as `ryukei::measure::thin` has it: the cosine.
const FACING: f64 = -0.5;

/// A place found at 118 degrees or more is reported too, with its angles.
/// Two faces are only let go when nowhere reaches 120, and between walls at
/// just that, a hexagon's or a dovetail's, nothing but such room would tell.
const NEARLY: f64 = -COS_62;

/// The cosine of 62 degrees.
const COS_62: f64 = 0.469_471_562_785_890_8;

/// Two sides nearer to parallel than this don't close in on each other.
const PARALLEL: f64 = 1e-9;

/// How finely a gap is measured, metres.
const CLOSE: f64 = 1e-7;

/// How finely a slot's width is, once it is known to be one.
const WIDTH: f64 = 1e-6;

/// How finely it is measured first.
const ROUGH: f64 = 1e-5;

/// How many places of two faces are looked across, on the mesh.
const PLACES: usize = 1 << 12;

/// How many of them that look open are asked of the exact faces until one is
/// open, and how many more for a narrower one.
const ASKED: usize = 64;
const NARROWER: usize = 16;

/// How many pairs of pieces such places are looked for from, and how often
/// they are cut at most.
const PAIRS: usize = 1 << 16;
const HALVED: usize = 40;

/// How far such a place is moved into its face, metres: at a slot's mouth
/// the way across lies along the face beside it.
const INTO: f64 = 5e-6;

/// How many of one slot's pairs are.
const FINE: usize = 8;

/// The way between two places that are a slot's sides is within 60 degrees
/// of both normals: the cosine. Any farther and they only pass each other,
/// as two faces of one plane do, side by side.
const GLANCING: f64 = 0.5;

/// The same room for that: 62 degrees.
const NEARLY_GLANCING: f64 = COS_62;

/// How much of a hollow's own width counts: just under all of it. Every way
/// across a slot's round end is exactly that wide, so that one split into
/// two faces would report itself, or never be settled.
const HOLLOW: f64 = 0.98;

/// How many pairs of triangles, whole or cut, are looked at to show that
/// two faces only pass each other: at first, and of the few left once the
/// kernel has measured how near they are.
const CUTS: [usize; 2] = [1 << 15, 1 << 18];

/// What a piece counts for beyond its own cut when, cut, it still can't be
/// told how it bends: asking a free-form face that is most of what a cut
/// costs, and near a fold every smaller piece asks in vain again. Without it
/// the cuts above are no bound on the time (one pair of the Voron's took
/// minutes). A search that runs out of cuts this way can't tell, as any.
const RETRY: usize = 16;

/// The most one search of the kernel's for how near two faces come may
/// spend, in its units of work. The dearest that ever found a gap on the
/// Switchwire's parts took 129,882; one past this can't tell.
pub(super) const NEAREST: u64 = 200_000;

/// How many more, once some place can't be told: one that can be shown may
/// still be found.
const AFTER: usize = 1 << 11;

/// What a side as long as two pieces are apart counts for when it goes
/// neither way that matters, against one the normal turns a radian along.
const ASIDE: f64 = 0.3;

/// Two pieces whose normals turn by no more than this, radians, together
/// aren't cut again to tell which way they look.
const STILL: f64 = 0.01;

/// Two faces, how far apart they are at least and at most, and where.
#[derive(Clone, Copy, Debug)]
struct Close {
    faces: [FaceId; 2],
    points: [Point3; 2],
    lo: f64,
    hi: f64,
    /// Where they face each other, which may not be where they are nearest:
    /// `hi` is the width there, `lo` only how near they may be anywhere.
    aside: bool,
    /// Whether the kernel measured it.
    measured: bool,
}

impl Close {
    fn of(faces: [FaceId; 2], d: Value, points: [Point3; 2]) -> Self {
        let (v, b) = (d.value(), d.bound());
        let (lo, hi) = (v - b, v + b);
        Self {
            faces,
            points,
            lo,
            hi,
            aside: false,
            measured: true,
        }
    }
}

/// Whether two sides that look so ([`At::look`]) face each other with no
/// need of the room.
fn squarely((apart, across): (f64, f64)) -> bool {
    apart <= FACING + SLACK && across >= GLANCING - SLACK
}

/// The angle of a cosine, degrees.
fn degrees(cos: f64) -> f64 {
    let sin = ryukei::math::sqrt((1.0 - cos * cos).max(0.0));
    ryukei::math::atan2(sin, cos) * 180.0 / PI
}

/// Whether two boxes are no farther apart than `d`.
fn within(a: &Box3, b: &Box3, d: f64) -> bool {
    let gap = |a: [f64; 2], b: [f64; 2]| (b[0] - a[1]).max(a[0] - b[1]).max(0.0);
    let (p, q, r, s) = (a.min(), a.max(), b.min(), b.max());
    let apart = Vector3::new(
        gap([p.x, q.x], [r.x, s.x]),
        gap([p.y, q.y], [r.y, s.y]),
        gap([p.z, q.z], [r.z, s.z]),
    );
    apart.length() <= d + LINEAR_RESOLUTION
}

/// What there is between two faces.
enum Told {
    /// Nowhere are they a slot's sides: proven.
    Clear,
    Gap(Close),
    /// Only where one of them is hollower than what is asked for.
    Round,
    Unsure,
}

/// A look over two faces for a way across.
struct Look {
    /// From how many pairs of patches.
    most: usize,
    /// Where in a patch it starts, by its corners' weights.
    from: [f64; 3],
}

const FIRST: Look = Look {
    most: PLACES,
    from: [1.0 / 3.0; 3],
};

/// Only to say where a way may have been missed, so coarser, and elsewhere.
const SECOND: Look = Look {
    most: PLACES / 4,
    from: [0.3, 0.55, 0.15],
};

/// Why a pair is let go although it may be a slot.
const SEEN: &str = "a way between two faces that would be a slot's sides looked open on the \
                    body's mesh, and none was found open on the faces themselves";

/// The `k`th of `n` places when each is as far from those before it as can
/// be: `k`'s bits the other way round, where that is one of them.
fn turned(k: usize, n: usize) -> Option<usize> {
    let bits = n.next_power_of_two().trailing_zeros();
    let at = match bits {
        0 => 0,
        _ => k.reverse_bits() >> (usize::BITS - bits),
    };
    (at < n).then_some(at)
}

/// `most` of `all`, evenly, or all when there are no more.
fn evenly<T>(all: &[T], most: usize) -> impl Iterator<Item = &T> {
    let n = all.len().min(most);
    (0..n).map(move |k| &all[k * all.len() / n])
}

/// Whether anything stands between two faces that are nearer than was asked.
enum Way {
    /// Not here, where they may be farther apart than where they were found.
    Open(Close),
    /// At every place that was tried, by why none is known to be open.
    Shut(&'static str),
    /// So too, but the mesh has nothing in the way here.
    Seen(Point3),
    Unsure,
}

/// Where two sides face each other as a slot's do.
#[derive(Clone, Copy, Debug)]
struct Across {
    points: [Point3; 2],
    /// How wide the slot is there, at most.
    wide: f64,
}

/// Whether two sides are a slot's anywhere.
enum Pinch {
    /// Nowhere: proven.
    No,
    /// Here.
    Here(Across),
    Maybe,
}

/// Which places two sides are asked for.
#[derive(Clone, Copy)]
struct Ask {
    /// Nearer than this.
    reach: f64,
    /// The sides are at least this far apart everywhere.
    apart: f64,
    /// Whether how far across counts as it is, where the sides are nearest.
    /// Anywhere else a slot is as wide as [`across`] says.
    nearest: bool,
    /// How many pairs of pieces, whole or cut, are looked at.
    cuts: usize,
}

impl Ask {
    /// How far a way across `l` long goes along both normals at least, and
    /// along one of them.
    fn square(&self, l: f64) -> [f64; 2] {
        let glancing = GLANCING * l;
        match self.nearest {
            true => [glancing; 2],
            false => [glancing, glancing.max(l * l / self.reach)],
        }
    }
}

/// What a side is of.
#[derive(Clone, Copy)]
struct On<'a> {
    body: &'a Body,
    face: FaceId,
    surface: &'a Surface,
    /// Which way out its normal is.
    sense: Sense,
}

/// A place on a face: a triangle's corners and their outward normals, and
/// how far the normal may turn from them over it. None when it may turn
/// any way.
#[derive(Clone, Copy)]
struct Piece {
    points: [Point3; 3],
    uv: [Point2; 3],
    normals: [Vector3; 3],
    turn: Option<f64>,
    /// How far the face may be from it.
    off: f64,
    /// What its sides are, each from a corner to the next.
    rim: [Rim; 3],
    bend: Option<Bend>,
}

/// What a piece's side is.
#[derive(Clone, Copy)]
enum Rim {
    /// Between two pieces.
    Within,
    /// On the face's rim, along an edge between these two parameters: the
    /// face goes on past it as far as the curve does, which bends by no more
    /// than `second`, its second derivative's length.
    Along {
        edge: EdgeId,
        ends: [f64; 2],
        second: f64,
    },
    /// On the rim, somehow: the face may go on past it by the mesh's chord.
    Loose,
}

impl Rim {
    /// How far the face may go on past it; none when only the mesh knows.
    fn past(&self) -> Option<f64> {
        match self {
            Self::Within => Some(0.0),
            Self::Along {
                ends: [a, b],
                second,
                ..
            } => Some(second * (b - a) * (b - a) / 8.0),
            Self::Loose => None,
        }
    }
}

/// How a surface bends over a box of its parameters at most, certified.
#[derive(Clone, Copy)]
struct Bend {
    /// How fast its normal turns along each parameter.
    turn: [f64; 2],
    /// The lengths of its second derivatives, along the first, both and the
    /// second.
    second: [f64; 3],
    /// How far each parameter may go for each metre along the surface.
    wide: [f64; 2],
}

/// A face's mesh.
struct Side<'a> {
    /// None for flat patches alone.
    of: Option<On<'a>>,
    /// In the order `nodes` ranges over them.
    pieces: Vec<Piece>,
    /// The first is the root; none for no pieces.
    nodes: Vec<Node>,
    /// How far the face may be from it.
    off: f64,
    /// How far its corners may be from the face.
    loose: f64,
    /// What no tool as wide touches it, metres: twice its radius where it
    /// is hollow all over, or no limit.
    hollow: f64,
    /// The way both faces go straight, when only their cross-section is
    /// asked about: its places have no height along it.
    level: Option<Vector3>,
    /// The check's cancel. Whatever takes long looks at it at every step and
    /// gives up with any answer at all, so whoever asks one of these has to
    /// look at the job before believing it.
    stop: Option<&'a AtomicBool>,
}

/// Some of a face's pieces: the box that holds them, and the cone that
/// holds their normals.
struct Node {
    lo: Point3,
    hi: Point3,
    axis: Vector3,
    /// The cone's half-angle; a half turn when they may point any way.
    half: f64,
    range: [usize; 2],
    kids: Option<[usize; 2]>,
}

/// How many pieces a node isn't split at.
const LEAF: usize = 4;

impl At<'_> {
    /// This solid's gaps narrower than `limit`, metres, where `seen` is
    /// what its holes and corners took.
    pub(super) fn gaps(&self, limit: f64, seen: &Seen, solid: &Id, out: &mut Gaps) -> Result<()> {
        let body = &self.b.body;
        // At the limit is clear, so what measures as the limit within the
        // resolution isn't asked for.
        let threshold = limit - LINEAR_RESOLUTION;
        let corners: BTreeMap<FaceId, BTreeSet<VertexId>> =
            body.faces().map(|f| (f, vertices(body, f))).collect();
        let touch = |a: FaceId, b: FaceId| a == b || !corners[&a].is_disjoint(&corners[&b]);
        let edges = |f: FaceId| -> BTreeSet<EdgeId> {
            let fins = body.face_loops(f).flat_map(|l| body.loop_fins(l));
            fins.filter_map(|x| Some(body.fin(x)?.edge)).collect()
        };
        // A hole's wall against another's is the hole rules'; against
        // anything else, a post in it say, it is a side like any other.
        let hole = |p: &[FaceId; 2]| p.iter().all(|f| seen.hole.contains(f));

        let took = |f: &FaceId| seen.unsure.contains(f) || seen.hole.contains(f);
        // Every two whose boxes are near enough. Faces that share a corner
        // meet, and only pass each other or close in on it.
        let boxes: Vec<(FaceId, Box3)> = body.faces().map(|f| (f, face_box(body, f))).collect();
        let mut open: Vec<[FaceId; 2]> = boxes
            .par_iter()
            .enumerate()
            .flat_map_iter(|(k, (f, a))| {
                let near = boxes[k + 1..]
                    .iter()
                    .filter(|(_, b)| within(a, b, threshold));
                near.map(|(g, _)| [*f, *g])
            })
            .filter(|p| !hole(p) && !touch(p[0], p[1]))
            .collect();
        // A free-form face may close in on itself, which no pair shows.
        let alone = body.faces().filter(|f| {
            let surface = body.face(*f).and_then(|x| body.surface(x.surface));
            let plain = matches!(
                surface,
                Some(
                    Surface::Plane(_)
                        | Surface::Cylinder(_)
                        | Surface::Cone(_)
                        | Surface::Sphere(_)
                        | Surface::Torus(_)
                )
            );
            !plain && !took(f)
        });
        open.extend(alone.map(|f| [f, f]));
        let sides = self.sides(&open)?;
        let mut found: Vec<Close> = Vec::new();
        let near = self.may_face(&open, &sides, threshold)?;
        let told: Result<Vec<Told>> = near
            .par_iter()
            .map(|&(pair, _)| {
                self.job.check()?;
                let told = self.tell(pair, &sides, threshold);
                self.job.check()?;
                Ok(told)
            })
            .collect();
        let (mut undecided, mut rounds) = (Vec::new(), Vec::new());
        for ((pair, at), told) in near.into_iter().zip(told?) {
            match told {
                Told::Clear => {}
                Told::Gap(t) => found.push(t),
                Told::Round => rounds.push(pair),
                Told::Unsure => undecided.push((pair, at)),
            }
        }
        // Two walls that may close in on a rounded corner are told by where
        // they are nearest.
        if !found.is_empty() {
            self.skin();
        }
        let mut slots_only = |found: &mut Vec<Close>| -> Result<Vec<([FaceId; 2], Point3)>> {
            let closing: Result<Vec<bool>> = found
                .par_iter_mut()
                .map(|t| {
                    let [a, b] = t.faces;
                    let corner = |f: &FaceId| *f != a && *f != b && touch(*f, a) && touch(*f, b);
                    if t.faces.iter().all(took) || !seen.round.iter().any(corner) {
                        return Ok(false);
                    }
                    if !t.measured
                        && let Some(near) = self.close(t.faces, f64::INFINITY, ROUGH)?
                        && self.facing(&near)
                    {
                        *t = near;
                    }
                    Ok(self.narrows(t, &seen.round, &touch))
                })
                .collect();
            let mut pass = |why| *out.passed.entry(why).or_default() += 1;
            let mut closing = closing?.into_iter();
            found.retain(|t| {
                let closing = closing.next() == Some(true);
                if t.faces.iter().all(took) {
                    pass("the sides of a wall that may be a hole's aren't taken for a slot's");
                } else if closing {
                    pass("where two walls close in on a rounded corner isn't taken for a slot");
                } else {
                    return true;
                }
                false
            });
            // Nor is one a slot's with something in the way.
            let ways: Result<Vec<Way>> = found
                .par_iter()
                .map(|t| {
                    self.job.check()?;
                    let way = self.between(t, &sides, threshold);
                    self.job.check()?;
                    Ok(way)
                })
                .collect();
            let (all, mut doubted) = (std::mem::take(found), Vec::new());
            for (t, way) in all.into_iter().zip(ways?) {
                match way {
                    Way::Open(t) => found.push(t),
                    Way::Shut(why) => pass(why),
                    Way::Seen(at) => {
                        pass(SEEN);
                        let place = ryumfg::Place {
                            members: self.faces_named(t.faces),
                            at: array(at),
                        };
                        out.places.entry(SEEN).or_default().push(place);
                    }
                    Way::Unsure => doubted.push((t.faces, t.points[0])),
                }
            }
            Ok(doubted)
        };
        let doubted = slots_only(&mut found)?;

        // Pairs whose sides touch are one slot, as its walls and the
        // rounding at their feet are.
        let same = |[p, q]: [FaceId; 2], [r, s]: [FaceId; 2]| {
            touch(p, r) && touch(q, s) || touch(p, s) && touch(q, r)
        };
        // One beside a slot that is too narrow already changes only how near
        // its sides may be.
        let (beside, undecided): (Vec<_>, Vec<_>) = undecided.into_iter().partition(|(pair, _)| {
            pair[0] != pair[1] && found.iter().any(|t| same(t.faces, *pair))
        });
        // The rest where they are nearest, which takes the longest.
        let told: Result<Vec<Told>> = undecided
            .par_iter()
            .map(|&(pair, _)| {
                self.job.check()?;
                let told = self.measured(pair, &sides, threshold)?;
                self.job.check()?;
                Ok(told)
            })
            .collect();
        let mut left = doubted;
        let mut late = Vec::new();
        for (at, told) in undecided.into_iter().zip(told?) {
            match told {
                Told::Clear => {}
                Told::Gap(t) => late.push(t),
                Told::Round => rounds.push(at.0),
                Told::Unsure => left.push(at),
            }
        }
        left.extend(slots_only(&mut late)?);
        found.extend(late);
        // What isn't measured, and what faces a hollow from farther, still
        // goes on from one slot's side to the next.
        let mut links: Vec<[FaceId; 2]> = beside.iter().map(|(pair, _)| *pair).collect();
        links.extend(&rounds);
        left.extend(beside);

        let mut slots: Vec<Vec<Close>> = Vec::new();
        while let Some(first) = found.pop() {
            let mut slot = vec![first];
            let mut next = 0;
            let mut pairs = vec![first.faces];
            while let Some(&on) = pairs.get(next) {
                let (with, rest): (Vec<Close>, _) =
                    found.into_iter().partition(|t| same(on, t.faces));
                pairs.extend(with.iter().map(|t| t.faces));
                slot.extend(with);
                found = rest;
                let (with, rest): (Vec<_>, _) = links.into_iter().partition(|p| same(on, *p));
                pairs.extend(with);
                links = rest;
                next += 1;
            }
            slots.push(slot);
        }
        // The nearest are measured finely.
        let fine = |slot: &mut Vec<Close>| -> Result<()> {
            for _ in 0..FINE {
                let best = slot.iter().map(|t| t.hi).fold(f64::INFINITY, f64::min);
                let least = slot
                    .iter_mut()
                    .min_by(|a, b| a.lo.total_cmp(&b.lo).then_with(|| a.faces.cmp(&b.faces)))
                    .expect("never empty");
                let tight = |t: &Close| t.hi - t.lo <= 2.0 * WIDTH;
                if least.measured {
                    if !least.aside
                        && !tight(least)
                        && let Some(t) = self.close(least.faces, f64::INFINITY, WIDTH)?
                        && t.hi - t.lo < least.hi - least.lo
                        && self.open(&t, &sides) == Some(true)
                    {
                        *least = t;
                    }
                    break;
                }
                least.measured = true;
                match self.close(least.faces, best, ROUGH)? {
                    Some(t)
                        if t.lo < best
                            && self.facing(&t)
                            && self.open(&t, &sides) == Some(true) =>
                    {
                        *least = t;
                    }
                    Some(t) => least.lo = least.lo.max(t.lo).min(least.hi),
                    None => {}
                }
            }
            Ok(())
        };
        slots.par_iter_mut().map(fine).collect::<Result<()>>()?;
        self.job.check()?;
        for slot in slots {
            let least = slot
                .iter()
                .min_by(|a, b| a.hi.total_cmp(&b.hi).then_with(|| a.faces.cmp(&b.faces)))
                .expect("never empty");
            let mut faces: BTreeSet<FaceId> = slot.iter().flat_map(|t| t.faces).collect();
            // One that couldn't be told may be nearer than the slot is wide.
            let mut nearer = least.lo;
            left.retain(|(pair, _)| {
                let beside = pair[0] != pair[1] && slot.iter().any(|t| same(t.faces, *pair));
                if beside {
                    faces.extend(pair);
                    if let [Some(a), Some(b)] = pair.map(|f| sides.get(&f)) {
                        nearer = nearer.min(a.apart(b)[0]);
                    }
                }
                !beside
            });
            // Only beside it, along an edge of both its sides.
            rounds.retain(|&[p, q]| {
                let on = |a: FaceId, b: FaceId| a == b || !edges(a).is_disjoint(&edges(b));
                let beside = slot.iter().any(|t| {
                    on(p, t.faces[0]) && on(q, t.faces[1]) || on(p, t.faces[1]) && on(q, t.faces[0])
                });
                if beside {
                    faces.extend([p, q]);
                }
                !beside
            });
            // Nor does one that faces the other somewhere less near.
            let told = slot.iter().filter(|t| !t.aside || t.hi < least.hi);
            let lo = told.map(|t| t.lo).fold(nearer, f64::min);
            let [p, q] = least.points;
            out.gaps.push(Gap {
                features: self.whose(faces.iter().copied(), solid),
                members: self.faces_named(faces.iter().copied()),
                at: array(p + (q - p) * 0.5),
                width: Interval::point(lo.max(0.0)).hull(Interval::point(least.hi)),
                straight: Some((q - p).length()).filter(|d| least.aside && least.hi - d > WIDTH),
                lean: match slot.iter().filter_map(|t| self.look(t)).any(squarely) {
                    true => None,
                    false => self.look(least).map(|(m, n)| [m, n].map(degrees)),
                },
            });
        }
        if !rounds.is_empty() {
            let why = "what faces a wall more hollow than the tool isn't taken for a slot's side";
            *out.passed.entry(why).or_default() += rounds.len();
        }
        out.gaps.sort_by(|a, b| a.members.cmp(&b.members));
        for all in out.places.values_mut() {
            all.sort_by(|a, b| a.members.cmp(&b.members));
        }
        for (pair, at) in left {
            let faces: BTreeSet<FaceId> = pair.into_iter().collect();
            let why = match faces.len() {
                1 => "how near a free-form face comes to itself isn't measured",
                _ => "how far apart two faces are can't be told",
            };
            out.unsure.push(Unsure {
                reason: why.into(),
                features: self.whose(faces.iter().copied(), solid),
                members: self.faces_named(faces.iter().copied()),
                at: Some(array(at)),
                whole: false,
            });
        }
        Ok(())
    }

    /// What the meshes tell of two faces that may face each other across less
    /// than `reach`: a place where they do, or proof that they only pass
    /// each other.
    fn tell(&self, pair: [FaceId; 2], sides: &BTreeMap<FaceId, Side<'_>>, reach: f64) -> Told {
        let [Some(a), Some(b)] = pair.map(|f| sides.get(&f)) else {
            return Told::Unsure;
        };
        let same = pair[0] == pair[1];
        let (all, reach) = (reach, reach.min(a.hollow).min(b.hollow));
        let clear = || a.let_go(b, same, [reach, all]);
        let ask = Ask {
            reach,
            apart: 0.0,
            nearest: false,
            cuts: CUTS[0],
        };
        let place = match a.faced(b, same, reach) {
            Some(x) => x,
            None => match a.asked(b, same, ask) {
                Pinch::No if same => return clear(),
                // Nor where they are nearest, if that can be told of these.
                Pinch::No => {
                    let [apart, near] = a.apart(b);
                    let ask = Ask {
                        reach: (near + LINEAR_RESOLUTION).min(reach),
                        apart,
                        nearest: true,
                        cuts: CUTS[0],
                    };
                    match apart < reach {
                        false => return clear(),
                        true => match a.asked(b, false, ask) {
                            Pinch::No => return clear(),
                            // As near as they come, and not only nearly.
                            Pinch::Here(x) if x.wide - apart <= ROUGH => x,
                            _ => return Told::Unsure,
                        },
                    }
                }
                Pinch::Maybe => return Told::Unsure,
                Pinch::Here(x) => x,
            },
        };
        Told::Gap(Close {
            faces: pair,
            points: place.points,
            lo: if same {
                0.0
            } else {
                a.apart(b)[0].min(place.wide)
            },
            hi: place.wide,
            aside: true,
            measured: same,
        })
    }

    /// The same of two that the meshes don't tell, from where they are
    /// nearest.
    fn measured(
        &self,
        pair: [FaceId; 2],
        sides: &BTreeMap<FaceId, Side<'_>>,
        reach: f64,
    ) -> Result<Told> {
        if pair[0] == pair[1] {
            return Ok(Told::Unsure);
        }
        let [Some(a), Some(b)] = pair.map(|f| sides.get(&f)) else {
            return Ok(Told::Unsure);
        };
        let (all, reach) = (reach, reach.min(a.hollow).min(b.hollow));
        let clear = || a.let_go(b, false, [reach, all]);
        let ask = |reach, apart, nearest, cuts| Ask {
            reach,
            apart,
            nearest,
            cuts,
        };
        let gap = |x: Across, lo: f64| {
            Told::Gap(Close {
                faces: pair,
                points: x.points,
                lo: lo.min(x.wide),
                hi: x.wide,
                aside: true,
                measured: false,
            })
        };
        // Anywhere squarely, for longer than at first; then where they are
        // nearest, as far as the meshes know.
        let [apart, near] = a.apart(b);
        let anywhere = match a.asked(b, false, ask(reach, apart, false, CUTS[1])) {
            Pinch::Here(x) => return Ok(gap(x, apart)),
            Pinch::No => true,
            Pinch::Maybe => false,
        };
        if near < reach {
            match a.pinch(
                b,
                false,
                ask(near + LINEAR_RESOLUTION, apart, true, CUTS[0]),
            ) {
                Pinch::Here(x) if x.wide < reach && x.wide - apart <= ROUGH => {
                    return Ok(gap(x, apart));
                }
                // Measuring how near they are would tell no more.
                Pinch::No if anywhere => return Ok(clear()),
                Pinch::No => return Ok(Told::Unsure),
                _ => {}
            }
        }
        // Finely only when it is too close to tell.
        for tolerance in [ROUGH, CLOSE] {
            match self.close(pair, reach, tolerance)? {
                Some(t) if t.lo >= reach => return Ok(clear()),
                Some(t) if t.hi >= reach => {}
                Some(t) if self.facing(&t) => return Ok(Told::Gap(t)),
                // Nor anywhere as near.
                Some(t) if anywhere => {
                    let there = ask(t.hi, t.lo, true, CUTS[1]);
                    return Ok(match a.asked(b, false, there) {
                        Pinch::No => clear(),
                        _ => Told::Unsure,
                    });
                }
                _ => break,
            }
        }
        Ok(Told::Unsure)
    }

    /// Two faces' distance to `within`, unless it is past `clear`.
    fn close(&self, faces: [FaceId; 2], clear: f64, within: f64) -> Result<Option<Close>> {
        let body = &self.b.body;
        let size = {
            let [a, b] = faces.map(|f| face_box(body, f));
            let all = a.union(&b);
            (all.max() - all.min()).length().max(CLOSE)
        };
        let opts = DistanceOptions {
            tolerance: within / size,
            clear_of: clear.is_finite().then_some(clear),
            ..DistanceOptions::default()
        };
        let side = |f: FaceId| (body, Entity::Face(f), &Rigid::IDENTITY);
        let work = crate::work::work(self.job).with_budget(self.nearest);
        match distance_with(side(faces[0]), side(faces[1]), &opts, &work) {
            Ok(d) => Ok(Some(Close::of(faces, d.distance, d.points))),
            Err(e) => match crate::work::stopped(&e, self.job) {
                Some(e) => Err(e),
                None => Ok(None),
            },
        }
    }

    /// Whether the straight way between `t`'s two places is open; none when
    /// it can't be told.
    fn open(&self, t: &Close, sides: &BTreeMap<FaceId, Side<'_>>) -> Option<bool> {
        let [a, b] = [0, 1].map(|k| sides.get(&t.faces[k])?.into(t.points[k]));
        self.passable(a?, b?)
    }

    /// The same of two places just inside their faces, each with its
    /// outward normal: from a little off one to a little off the other.
    fn passable(&self, (p, m): (Point3, Vector3), (q, n): (Point3, Vector3)) -> Option<bool> {
        let off = (0.1 * (q - p).length()).min(CLOSE);
        self.sight(p + m * off, q + n * off)
    }

    /// What there is between the faces of `t`, found under `reach`: `t`
    /// itself when its way is open, or another place of theirs whose is.
    fn between(&self, t: &Close, sides: &BTreeMap<FaceId, Side<'_>>, reach: f64) -> Way {
        let first = self.open(t, sides);
        if first == Some(true) {
            return Way::Open(*t);
        }
        let [Some(a), Some(b)] = t.faces.map(|f| sides.get(&f)) else {
            return Way::Unsure;
        };
        // The mesh tells soon where it is worth asking.
        let mut last = None;
        let (mut all, more) = a.places(b, t.faces[0] == t.faces[1], reach, &FIRST);
        if let Some(skin) = self.skin() {
            all.retain(|x| !a.stopped() && !skin.struck(x.points, t.faces, &mut last));
        }
        let mut shut = first == Some(false);
        let mut found: Option<Across> = None;
        // From one end of what is left to the other, ever more finely: what
        // stands in the way at the narrowest may leave the rest open. Once
        // one is, the same among the narrower ones.
        let (mut most, mut step) = (all.len(), 0);
        let mut asked = 0;
        while step < most.next_power_of_two()
            && most > 0
            && !a.stopped()
            && asked < if found.is_some() { NARROWER } else { ASKED }
        {
            let at = turned(step, most);
            step += 1;
            let Some(at) = at else {
                continue;
            };
            asked += 1;
            let x = all[at];
            let [p, q] = x.points;
            let two = a.into(p).zip(b.into(q));
            match two.and_then(|(p, q)| self.passable(p, q)) {
                Some(true) => {
                    if found.is_none() {
                        asked = 0;
                    }
                    found = Some(x);
                    (most, step) = (at, 0);
                }
                Some(false) => {}
                None => shut = false,
            }
        }
        if let Some(x) = found {
            return Way::Open(Close {
                faces: t.faces,
                points: x.points,
                lo: t.lo,
                hi: x.wide,
                aside: true,
                // The kernel finds the nearest, which is shut.
                measured: true,
            });
        }
        if !shut {
            return Way::Unsure;
        }
        // Whoever reads it should know where one may have been missed: a
        // second look, elsewhere on the two.
        let middle = |x: &Across| x.points[0] + (x.points[1] - x.points[0]) * 0.5;
        if let Some(skin) = self.skin() {
            let seen = all.first().map(middle).or_else(|| {
                let (all, _) = a.places(b, t.faces[0] == t.faces[1], reach, &SECOND);
                let mut open = all
                    .iter()
                    .filter(|x| !skin.struck(x.points, t.faces, &mut last));
                open.next().map(middle)
            });
            if let Some(at) = seen {
                return Way::Seen(at);
            }
        }
        Way::Shut(match asked < ASKED && !more {
            true => "no open way was found between two faces that would be a slot's sides",
            false => {
                "no open way was found between two faces that would be a slot's sides, and \
                 there was more to look at"
            }
        })
    }

    /// Face `f`'s outward normal at its point nearest `p`.
    fn outward(&self, f: FaceId, p: Point3) -> Option<Vector3> {
        let body = &self.b.body;
        let face = body.face(f)?;
        let s = body.surface(face.surface)?;
        let (u, v) = s.project(p).param;
        let n = s.normal(u, v)?.get();
        Some(match face.sense {
            Sense::Forward => n,
            Sense::Reversed => -n,
        })
    }

    /// The cosines at `t`'s points of how far apart the outward normals are
    /// and of the way across against the worse of the two.
    fn look(&self, t: &Close) -> Option<(f64, f64)> {
        let [p, q] = t.points;
        let m = self.outward(t.faces[0], p)?;
        let n = self.outward(t.faces[1], q)?;
        let d = (q - p).normalize()?.get();
        Some((m.dot(n), m.dot(d).min(-n.dot(d))))
    }

    /// Whether `t`'s faces face each other where they are nearest.
    fn facing(&self, t: &Close) -> bool {
        let [p, q] = t.points;
        let (Some(m), Some(n)) = (self.outward(t.faces[0], p), self.outward(t.faces[1], q)) else {
            return false;
        };
        let d = q - p;
        let square = m.dot(d).min(-n.dot(d));
        m.dot(n) <= NEARLY && square > 0.0 && square >= NEARLY_GLANCING * d.length()
    }

    /// Whether `t`'s sides are narrowest where one rounded corner joins
    /// them, and widen from there: a sharp angle, whose corner is judged by
    /// its radius. A slot's round end joins sides that run alongside each
    /// other.
    fn narrows(
        &self,
        t: &Close,
        round: &BTreeSet<FaceId>,
        touch: &impl Fn(FaceId, FaceId) -> bool,
    ) -> bool {
        let body = &self.b.body;
        let surface = |f: FaceId| body.face(f).and_then(|f| body.surface(f.surface));
        let [a, b] = t.faces;
        let (Some(m), Some(n)) = (self.outward(a, t.points[0]), self.outward(b, t.points[1]))
        else {
            return false;
        };
        if m.cross(n).length() <= PARALLEL {
            return false;
        }
        round.iter().any(|&f| {
            let on = |p: Point3| surface(f).is_some_and(|s| s.project(p).distance <= 1e-6);
            f != a && f != b && touch(f, a) && touch(f, b) && t.points.iter().all(|p| on(*p))
        })
    }

    /// Which of `pairs` may face each other within `reach`, each with a
    /// place it may be; the rest certainly don't anywhere.
    fn may_face(
        &self,
        pairs: &[[FaceId; 2]],
        sides: &BTreeMap<FaceId, Side<'_>>,
        reach: f64,
    ) -> Result<Vec<([FaceId; 2], Point3)>> {
        let found: Result<Vec<_>> = pairs
            .par_iter()
            .map(|&[a, b]| {
                self.job.check()?;
                let at = match (sides.get(&a), sides.get(&b)) {
                    (Some(p), Some(q)) => p.may_face(q, a == b, reach),
                    _ => Some(self.middle(&[a])),
                };
                self.job.check()?;
                Ok(at.map(|at| ([a, b], at)))
            })
            .collect();
        Ok(found?.into_iter().flatten().collect())
    }

    /// The faces of `pairs` meshed, those that mesh.
    fn sides(&self, pairs: &[[FaceId; 2]]) -> Result<BTreeMap<FaceId, Side<'_>>> {
        let body = &self.b.body;
        let want: BTreeSet<FaceId> = pairs.iter().flatten().copied().collect();
        // The free-form ones are meshed already.
        let had = self.free.get();
        let rest: Vec<FaceId> = want
            .iter()
            .copied()
            .filter(|f| had.is_none_or(|m| m.faces.iter().all(|x| x.face != *f)))
            .collect();
        let own = self.meshed(&rest)?;
        let meshes: Vec<(&BodyMesh, Alongs)> = had
            .into_iter()
            .chain(&own)
            .map(|m| (m, alongs(m)))
            .collect();
        let all: Vec<(&BodyMesh, &Alongs, &FaceMesh)> = meshes
            .iter()
            .flat_map(|(m, along)| m.faces.iter().map(move |f| (*m, along, f)))
            .filter(|(_, _, f)| want.contains(&f.face))
            .collect();
        let stop = self.job.kernel_cancel();
        let sides = all
            .into_par_iter()
            .filter_map(|m| Side::meshed(body, m, (CHORD, TURN), stop))
            .collect();
        self.job.check()?;
        Ok(sides)
    }
}

/// Which edge goes between two of a mesh's positions, the lesser first, and
/// its parameters there; none where two do.
type Alongs = BTreeMap<[u32; 2], Option<(EdgeId, [f64; 2])>>;

fn alongs(mesh: &BodyMesh) -> Alongs {
    let mut out = Alongs::new();
    for e in &mesh.edges {
        for (two, t) in e.positions.windows(2).zip(e.params.windows(2)) {
            let (two, t) = match two[0] <= two[1] {
                true => ([two[0], two[1]], [t[0], t[1]]),
                false => ([two[1], two[0]], [t[1], t[0]]),
            };
            let one = Some((e.edge, t));
            out.entry(two).and_modify(|x| *x = None).or_insert(one);
        }
    }
    out
}

/// How far a face may go on past a piece's sides; none when only the mesh
/// knows.
fn past(rim: &[Rim; 3]) -> Option<f64> {
    let mut all = rim.iter().map(Rim::past);
    all.try_fold(0.0, |m, x| Some(f64::max(m, x?)))
}

/// How far a face's normal may turn over a piece, and how far it may be
/// from it, by what is known of its surface and its rim.
fn held_to(
    bend: Option<&Bend>,
    uv: &[Point2; 3],
    rim: &[Rim; 3],
    loose: f64,
) -> Option<(f64, f64)> {
    let (bend, past) = (bend?, past(rim)?);
    let off = bend.bulge(uv, past) + past + 2.0 * loose + LINEAR_RESOLUTION;
    Some((bend.turned(uv, past), off))
}

impl<'a> Side<'a> {
    /// Whether the check has been cancelled.
    fn stopped(&self) -> bool {
        self.stop.is_some_and(|s| s.load(Ordering::Relaxed))
    }

    /// Face `f` as `mesh` has it, whose edges are `along`, meshed to `chord`
    /// and `most` a turn.
    fn meshed(
        body: &'a Body,
        (mesh, along, f): (&BodyMesh, &Alongs, &FaceMesh),
        (chord, most): (f64, f64),
        stop: Option<&'a AtomicBool>,
    ) -> Option<(FaceId, Self)> {
        let face = body.face(f.face)?;
        let surface = body.surface(face.surface)?;
        // A mesh is off by the chord, and at an edge by its tolerance.
        let loose = body
            .face_loops(f.face)
            .flat_map(|l| body.loop_fins(l))
            .filter_map(|x| Some(body.edge(body.fin(x)?.edge)?.tolerance.get()))
            .fold(0.0, f64::max);
        let off = chord + 2.0 * loose + LINEAR_RESOLUTION;
        let range = f.triangles.start as usize..f.triangles.end as usize;
        // How many triangles have each side: a rim's is only one's.
        let at = |c: u32| mesh.corners[c as usize].position;
        let mut sides: BTreeMap<[u32; 2], u32> = BTreeMap::new();
        for t in &mesh.triangles[range.clone()] {
            for k in 0..3 {
                let [a, b] = [t[k], t[(k + 1) % 3]].map(at);
                *sides.entry([a.min(b), a.max(b)]).or_default() += 1;
            }
        }
        let pieces: Vec<Piece> = mesh.triangles[range]
            .iter()
            .take_while(|_| !stop.is_some_and(|s| s.load(Ordering::Relaxed)))
            .map(|t| {
                let c = t.map(|i| mesh.corners[i as usize]);
                let points = c.map(|c| mesh.positions[c.position as usize]);
                let uv = c.map(|c| c.uv);
                // The mesh holds it to so much a turn too, but for a
                // strip's pieces and those about as small as the chord,
                // across or along: a small fillet's are all like that.
                let rim = std::array::from_fn(|k| {
                    let [a, b] = [t[k], t[(k + 1) % 3]].map(at);
                    let two = [a.min(b), a.max(b)];
                    if sides[&two] > 1 || a == b {
                        return Rim::Within;
                    }
                    let Some(Some((edge, ends))) = along.get(&two) else {
                        return Rim::Loose;
                    };
                    let bound = body.edge(*edge).and_then(|e| body.curve(e.curve));
                    let bound = bound.map(|c| c.derivative_bound(*ends).d2);
                    let [lo, hi] = *ends;
                    match bound.filter(|b| b.is_finite()) {
                        Some(second) => Rim::Along {
                            edge: *edge,
                            ends: if a < b { [lo, hi] } else { [hi, lo] },
                            second,
                        },
                        None => Rim::Loose,
                    }
                });
                let bend = Bend::of(surface, &uv, past(&rim).unwrap_or(off));
                let held = match f.strip || thinnest(&points) <= 2.0 * off {
                    true => None,
                    false => Some(most),
                };
                let own = held_to(bend.as_ref(), &uv, &rim, loose);
                Piece {
                    points,
                    uv,
                    normals: c.map(|c| c.normal.get()),
                    turn: least(own.map(|x| x.0), held),
                    off: own.map_or(off, |x| x.1.min(off)),
                    rim,
                    bend,
                }
            })
            .collect();
        let of = Some(On {
            body,
            face: f.face,
            surface,
            sense: face.sense,
        });
        let off = pieces.iter().map(|p| p.off).fold(0.0, f64::max);
        let mut side = Side::new(of, pieces, off, loose);
        side.stop = stop;
        side.hollow = side.hollows();
        Some((f.face, side))
    }

    fn new(of: Option<On<'a>>, mut pieces: Vec<Piece>, off: f64, loose: f64) -> Self {
        let mut nodes = Vec::new();
        if !pieces.is_empty() {
            let all = [0, pieces.len()];
            Node::split(&mut pieces, all, &mut nodes);
        }
        Side {
            of,
            pieces,
            nodes,
            off,
            loose,
            hollow: f64::INFINITY,
            level: None,
            stop: None,
        }
    }

    /// Whether somewhere on `self` is a slot's side with a place on `o` that
    /// `ask` asks for. Of two faces that go straight one way the
    /// cross-section is asked first: the way across is no shorter than it is
    /// there, and goes no farther along either normal, so what isn't there
    /// isn't anywhere. A long slot's walls and rounds take thousands of
    /// pieces otherwise, all alike.
    fn asked(&self, o: &Side<'_>, same: bool, ask: Ask) -> Pinch {
        if !same
            && let Some(way) = self.straight(o)
            && let (Some(a), Some(b)) = (self.leveled(way), o.leveled(way))
            && matches!(a.pinch(&b, false, ask), Pinch::No)
        {
            return Pinch::No;
        }
        self.pinch(o, same, ask)
    }

    /// What it is that `self` and `o` aren't a slot's sides under `reach`:
    /// clear when that is `all` that was asked for, or when it is proven
    /// for the rest too. Otherwise a hollow wall is why, which is said.
    fn let_go(&self, o: &Side<'_>, same: bool, [reach, all]: [f64; 2]) -> Told {
        let ask = Ask {
            reach: all,
            apart: 0.0,
            nearest: false,
            cuts: CUTS[0],
        };
        if reach >= all {
            return Told::Clear;
        }
        if self.faced(o, same, all).is_some() {
            return Told::Round;
        }
        match self.asked(o, same, ask) {
            Pinch::No => Told::Clear,
            Pinch::Here(_) | Pinch::Maybe => Told::Round,
        }
    }

    /// The way both faces go straight, square to every normal of theirs;
    /// not of two flat ones, which are soon told.
    fn straight(&self, o: &Side<'_>) -> Option<Vector3> {
        let of = |s: &Side<'_>| {
            let surface = s.of?.surface;
            let round = match surface {
                Surface::Cylinder(_) => true,
                Surface::Plane(_) => false,
                _ => return None,
            };
            Some((surface.frame()?.z().get(), round))
        };
        let ((a, round), (b, other)) = (of(self)?, of(o)?);
        let (way, off) = match (round, other) {
            (true, true) => (a, a.cross(b).length()),
            (true, false) => (a, a.dot(b).abs()),
            (false, true) => (b, a.dot(b).abs()),
            (false, false) => return None,
        };
        (off <= ANGULAR_RESOLUTION).then_some(way)
    }

    /// Its cross-section along `way`: every place moved to one height.
    /// A normal that isn't quite square to it counts for how far that is.
    fn leveled(&self, way: Vector3) -> Option<Side<'a>> {
        let high = self.nodes.first().map(|n| (n.hi - n.lo).length())?;
        let more = 2.0 * ANGULAR_RESOLUTION * (high + 1.0);
        let mut pieces = self.pieces.clone();
        for p in &mut pieces {
            p.points = p.points.map(|q| level(q, way));
            p.off += more;
        }
        let mut out = Side::new(self.of, pieces, self.off + more, self.loose + more);
        out.level = Some(way);
        out.stop = self.stop;
        Some(out)
    }

    /// How wide a tool has to be to touch it nowhere, a little less: twice
    /// its largest hollow radius, where it is hollow all over. A saddle is
    /// hollow one way only, a torus's inner side more one way than the
    /// other: a ball touches it by the tighter. No limit for a surface that
    /// may bend less between a mesh's corners than at them.
    fn hollows(&self) -> f64 {
        let Some(on) = self.of else {
            return f64::INFINITY;
        };
        let known = matches!(
            on.surface,
            Surface::Cylinder(_)
                | Surface::Cone(_)
                | Surface::Sphere(_)
                | Surface::Torus(_)
                | Surface::Pipe(_)
        );
        if !known || self.pieces.is_empty() {
            return f64::INFINITY;
        }
        let places = self.pieces.iter().flat_map(|p| p.uv);
        let radius = places.filter_map(|at| on.hollow(at));
        match radius.fold(0.0, f64::max) {
            0.0 => f64::INFINITY,
            r => 2.0 * HOLLOW * r,
        }
    }

    /// Somewhere on `self` that may face a place on `o` within `reach` of
    /// it, if there is one; `same` when `o` is `self`. Whole groups of
    /// pieces are let go at once where their cones or their boxes show that
    /// none of them can.
    fn may_face(&self, o: &Side<'_>, same: bool, reach: f64) -> Option<Point3> {
        if self.nodes.is_empty() || o.nodes.is_empty() {
            return None;
        }
        let off = self.off + o.off;
        let mut stack = vec![(0, 0)];
        while let Some((i, j)) = stack.pop() {
            if self.stopped() {
                return Some(self.pieces[0].points[0]);
            }
            let (a, b) = (&self.nodes[i], &o.nodes[j]);
            if !a.may_face(b, reach, off) {
                continue;
            }
            match (a.kids, b.kids) {
                (None, None) => {
                    for k in a.range[0]..a.range[1] {
                        for l in b.range[0]..b.range[1] {
                            let (x, y) = (&self.pieces[k], &o.pieces[l]);
                            if !(same && k == l)
                                && x.may_face(y, off, LEAST)
                                && x.within(y, reach + off)
                            {
                                return Some(x.points[0]);
                            }
                        }
                    }
                }
                // Each two of its own pieces once.
                (Some([p, q]), Some(_)) if same && i == j => {
                    stack.extend([(q, q), (p, q), (p, p)]);
                }
                (Some([p, q]), None) => stack.extend([(q, j), (p, j)]),
                (None, Some([p, q])) => stack.extend([(i, q), (i, p)]),
                (Some([p, q]), Some([r, s])) => {
                    stack.extend([(q, s), (q, r), (p, s), (p, r)]);
                }
            }
        }
        None
    }

    /// Whether somewhere on `self` is a slot's side with a place on `o` that
    /// `ask` asks for: by cutting triangles until each pair's bounds are
    /// tight, or a place is found.
    fn pinch(&self, o: &Side<'_>, same: bool, ask: Ask) -> Pinch {
        if self.nodes.is_empty() || o.nodes.is_empty() {
            return Pinch::Maybe;
        }
        let off = self.off + o.off;
        let mut left = ask.cuts;
        let mut maybe = false;
        let mut stack = vec![(0, 0)];
        while let Some((i, j)) = stack.pop() {
            if self.stopped() {
                return Pinch::Maybe;
            }
            let (a, b) = (&self.nodes[i], &o.nodes[j]);
            if !a.may_face(b, ask.reach, off) {
                continue;
            }
            match (a.kids, b.kids) {
                (None, None) => {
                    for k in a.range[0]..a.range[1] {
                        for l in b.range[0]..b.range[1] {
                            let two = [&self.pieces[k], &o.pieces[l]];
                            if same && k == l {
                                continue;
                            }
                            match self.pinches(o, two, ask, &mut left) {
                                Pinch::No => {}
                                Pinch::Maybe if left > 0 => maybe = true,
                                told => return told,
                            }
                        }
                    }
                }
                (Some([p, q]), Some(_)) if same && i == j => {
                    stack.extend([(q, q), (p, q), (p, p)]);
                }
                (Some([p, q]), None) => stack.extend([(q, j), (p, j)]),
                (None, Some([p, q])) => stack.extend([(i, q), (i, p)]),
                (Some([p, q]), Some([r, s])) => {
                    stack.extend([(q, s), (q, r), (p, s), (p, r)]);
                }
            }
        }
        if maybe { Pinch::Maybe } else { Pinch::No }
    }

    /// How far apart the two faces are, at least and at most.
    fn apart(&self, o: &Side<'_>) -> [f64; 2] {
        let tree = |s: &Side<'_>| MeshTree::new(s.pieces.iter().map(|p| p.points).collect());
        let near = tree(self).nearest(&tree(o)).map_or(0.0, |n| n.distance);
        let off = self.off + o.off;
        [(near - off).max(0.0), near + off]
    }

    /// The same of `x`, a piece of `self`, and `y`, of `o`. The longer of two
    /// triangles is cut until it is told or `left` runs out.
    fn pinches(&self, o: &Side<'_>, [x, y]: [&Piece; 2], ask: Ask, left: &mut usize) -> Pinch {
        let mut maybe = false;
        let mut stack = vec![(*x, *y)];
        while let Some((x, y)) = stack.pop() {
            if *left == 0 || self.stopped() {
                *left = 0;
                return Pinch::Maybe;
            }
            *left -= 1;
            let off = x.off + y.off;
            if let Some(found) = self.meets(o, &x, &y, ask) {
                return Pinch::Here(found);
            }
            if x.passes(&y, ask, off) {
                continue;
            }
            let long = longest(&x.points).max(longest(&y.points));
            // As small as what isn't known of where the faces are, only which
            // way they look can still be told better.
            let small = long <= 0.25 * off.max(CLOSE);
            let turns = [x.turn, y.turn].map(|t| t.unwrap_or(PI));
            if small && turns[0] + turns[1] <= STILL || long <= CLOSE {
                maybe = true;
                *left = (*left).min(AFTER);
                continue;
            }
            let (p, q) = (x.worst(&y), y.worst(&x));
            let failed = match p.1 >= q.1 {
                true => {
                    let (halves, failed) = self.cut(&x, p.0);
                    stack.extend(halves.map(|t| (t, y)));
                    failed
                }
                false => {
                    let (halves, failed) = o.cut(&y, q.0);
                    stack.extend(halves.map(|t| (x, t)));
                    failed
                }
            };
            // A piece whose bend can't be told costs far more to cut, and
            // tells little.
            *left = left.saturating_sub(RETRY * failed);
        }
        if maybe { Pinch::Maybe } else { Pinch::No }
    }

    /// Where a corner of `x` and one of `y` face each other as `ask` asks,
    /// both on their faces.
    fn meets(&self, o: &Side<'_>, x: &Piece, y: &Piece, ask: Ask) -> Option<Across> {
        let on = |s: &Side<'_>, uv: Point2| {
            let place = |x: On<'_>| point_in_face(x.body, x.face, uv);
            s.of.is_none_or(|x| place(x).is_ok_and(|at| at != Place::Outside))
        };
        for i in 0..3 {
            for j in 0..3 {
                let (p, q) = (x.points[i], y.points[j]);
                let Some(wide) = across([p, q], [x.normals[i], y.normals[j]]) else {
                    continue;
                };
                let wide = match ask.nearest {
                    true => (q - p).length(),
                    false => wide + self.loose + o.loose,
                };
                if wide < ask.reach && on(self, x.uv[i]) && on(o, y.uv[j]) {
                    return Some(Across {
                        points: [p, q],
                        wide,
                    });
                }
            }
        }
        None
    }

    /// A piece cut in two at the middle of the side that starts at corner
    /// `k`, on the face itself, each half's turn told anew.
    fn cut(&self, t: &Piece, k: usize) -> ([Piece; 2], usize) {
        let mut failed = 0;
        let [a, b, c] = [k, (k + 1) % 3, (k + 2) % 3];
        let flat = t.points[a] + (t.points[b] - t.points[a]) * 0.5;
        let uv = self.middle(t, a, b);
        // On the rim, the middle of the edge there, so that each half's side
        // is nearer to it than the whole's.
        let (uv, sides) = match (t.rim[a], self.of) {
            (Rim::Within, _) => (uv, [Rim::Within; 2]),
            (Rim::Along { edge, ends, second }, Some(on)) => match on.rim(edge, ends, uv) {
                Some(uv) => {
                    let mid = 0.5 * (ends[0] + ends[1]);
                    let half = |ends| Rim::Along { edge, ends, second };
                    (uv, [half([ends[0], mid]), half([mid, ends[1]])])
                }
                None => (uv, [Rim::Loose; 2]),
            },
            _ => (uv, [Rim::Loose; 2]),
        };
        let there = self.of.and_then(|on| {
            let s = on.surface;
            let n = s.normal(uv.x, uv.y)?.get();
            let p = s.point(uv.x, uv.y);
            Some((
                self.level.map_or(p, |way| level(p, way)),
                match on.sense {
                    Sense::Forward => n,
                    Sense::Reversed => -n,
                },
            ))
        });
        let mut half = |first: bool| {
            let mut h = *t;
            let k = if first { b } else { a };
            h.uv[k] = uv;
            h.points[k] = there.map_or(flat, |x| x.0);
            if let Some((_, n)) = there {
                h.normals[k] = n;
            }
            // The new side is none of the rim's.
            h.rim[a] = sides[usize::from(!first)];
            h.rim[if first { b } else { c }] = Rim::Within;
            // What holds over the whole holds over its half.
            h.bend = t
                .bend
                .or_else(|| Bend::of(self.of?.surface, &h.uv, past(&h.rim)?));
            failed += usize::from(h.bend.is_none() && past(&h.rim).is_some() && self.of.is_some());
            if let Some((turn, off)) = held_to(h.bend.as_ref(), &h.uv, &h.rim, self.loose) {
                h.turn = least(Some(turn), t.turn);
                h.off = off;
            } else {
                // The mesh's, which the whole's own may be less than.
                h.off = t.off.max(self.off);
                h.turn = t.turn;
            }
            h
        };
        let halves = [half(true), half(false)];
        (halves, failed)
    }

    /// The parameters in the middle of a piece's side. At a pole one of them
    /// is any, and the other end's is taken: the piece beside this one has
    /// another there, and both have to be cut at one place.
    fn middle(&self, t: &Piece, a: usize, b: usize) -> Point2 {
        let (p, q) = (t.uv[a], t.uv[b]);
        let mid = p + (q - p) * 0.5;
        let Some(on) = self.of else { return mid };
        let still = |at: Point2| {
            let e = on.surface.eval(at.x, at.y);
            [e.du.length() * (q.x - p.x), e.dv.length() * (q.y - p.y)]
                .map(|d| d.abs() <= 0.1 * LINEAR_RESOLUTION)
        };
        let (s, t) = (still(p), still(q));
        let of = |k: usize, p: f64, q: f64, mid: f64| match (s[k], t[k]) {
            (true, false) => q,
            (false, true) => p,
            _ => mid,
        };
        Point2::new(of(0, p.x, q.x, mid.x), of(1, p.y, q.y, mid.y))
    }

    /// A place on the face by `p`, moved a little into it, and its outward
    /// normal there.
    fn into(&self, p: Point3) -> Option<(Point3, Vector3)> {
        let on = self.of?;
        let to = |x: &Piece| {
            let one = MeshTree::new(vec![x.points]);
            let there = MeshTree::new(vec![[p; 3]]);
            one.nearest(&there).map_or(f64::INFINITY, |n| n.distance)
        };
        let near = self.pieces.iter().map(|x| (to(x), x));
        let (_, piece) = near.min_by(|a, b| a.0.total_cmp(&b.0))?;
        // Towards the middle of the piece it is on.
        let (u, v) = on.surface.project(p).param;
        let [a, b, c] = piece.uv;
        let mid = a + ((b - a) + (c - a)) * (1.0 / 3.0);
        let (pu, pv) = on.surface.periods();
        let round = |x: f64, to: f64, period: Option<f64>| match period {
            Some(t) => x + t * ((to - x) / t).round(),
            None => x,
        };
        let at = Point2::new(round(u, mid.x, pu), round(v, mid.y, pv));
        let far = (piece.middle() - p).length();
        let share = if far > 0.0 {
            (INTO / far).min(0.5)
        } else {
            0.0
        };
        let at = at + (mid - at) * share;
        let n = on.surface.normal(at.x, at.y)?.get();
        let n = match on.sense {
            Sense::Forward => n,
            Sense::Reversed => -n,
        };
        Some((on.surface.point(at.x, at.y), n))
    }

    /// Places all over the two where they are a slot's sides under `reach`,
    /// the narrowest first: the middles of the pairs of pieces that may have
    /// one, cut until there are many. So a long pin through a short groove is
    /// looked at where the groove is. And whether there are too many pairs to
    /// look at them all.
    fn places(&self, o: &Side<'_>, same: bool, reach: f64, look: &Look) -> (Vec<Across>, bool) {
        let ask = Ask {
            reach,
            apart: 0.0,
            nearest: false,
            cuts: 0,
        };
        let mut pairs = self.facing(o, same, ask);
        let more = pairs.len() >= PAIRS;
        for _ in 0..HALVED {
            if pairs.is_empty() || pairs.len() >= look.most || self.stopped() {
                break;
            }
            let halves = |(x, y): &(Piece, Piece)| {
                let (p, q) = (longest(&x.points), longest(&y.points));
                let side = |t: &Piece| {
                    let long = |k: usize| (t.points[(k + 1) % 3] - t.points[k]).length();
                    (1..3).fold(0, |m, k| if long(k) > long(m) { k } else { m })
                };
                match p >= q {
                    true => self.cut(x, side(x)).0.map(|t| (t, *y)),
                    false => o.cut(y, side(y)).0.map(|t| (*x, t)),
                }
            };
            pairs = pairs.iter().flat_map(halves).collect();
            pairs.retain(|(x, y)| !x.passes(y, ask, x.off + y.off));
        }
        let loose = self.loose + o.loose;
        // From inside either, which isn't on its face's edge, as a
        // step there would stand in the way, to the nearest on the other: a
        // long piece's own middle may be far along.
        let place = |(p, m): (Point3, Vector3), (q, n): (Point3, Vector3)| {
            let wide = across([p, q], [m, n])? + loose;
            (wide < reach).then_some(Across {
                points: [p, q],
                wide,
            })
        };
        let both = |(x, y): &(Piece, Piece)| {
            let from = |s: &Side<'_>, x: &Piece, o: &Side<'_>, y: &Piece| {
                let a = s.within(x, look.from)?;
                Some((a, o.within(y, y.nearest(a.0))?))
            };
            let one = from(self, x, o, y).and_then(|(a, b)| place(a, b));
            let other = from(o, y, self, x).and_then(|(b, a)| place(a, b));
            [one, other].into_iter().flatten()
        };
        let mut found: Vec<Across> = evenly(&pairs, look.most)
            .take_while(|_| !self.stopped())
            .flat_map(both)
            .collect();
        found.sort_by(|a, b| a.wide.total_cmp(&b.wide));
        (found, more)
    }

    /// The pairs of a piece of each that may have a place as `ask` asks.
    fn facing(&self, o: &Side<'_>, same: bool, ask: Ask) -> Vec<(Piece, Piece)> {
        let mut out = Vec::new();
        if self.nodes.is_empty() || o.nodes.is_empty() {
            return out;
        }
        let off = self.off + o.off;
        let mut stack = vec![(0, 0)];
        while let Some((i, j)) = stack.pop() {
            if self.stopped() {
                break;
            }
            let (a, b) = (&self.nodes[i], &o.nodes[j]);
            if !a.may_face(b, ask.reach, off) {
                continue;
            }
            match (a.kids, b.kids) {
                (None, None) => {
                    let of = |r: [usize; 2]| r[0]..r[1];
                    let two = of(a.range).flat_map(|k| of(b.range).map(move |l| (k, l)));
                    let two = two.filter(|(k, l)| !(same && k == l));
                    let two = two.map(|(k, l)| (self.pieces[k], o.pieces[l]));
                    out.extend(two.filter(|(x, y)| !x.passes(y, ask, x.off + y.off)));
                    if out.len() >= PAIRS {
                        break;
                    }
                }
                (Some([p, q]), None) => stack.extend([(q, j), (p, j)]),
                (None, Some([p, q])) => stack.extend([(i, q), (i, p)]),
                (Some([p, q]), Some([r, s])) => {
                    stack.extend([(q, s), (q, r), (p, s), (p, r)]);
                }
            }
        }
        out
    }

    /// The place `of` each corner of `t`, on the face, and its outward normal
    /// there.
    fn within(&self, t: &Piece, of: [f64; 3]) -> Option<(Point3, Vector3)> {
        let on = self.of?;
        let [a, b, c] = t.uv;
        let at = a + (b - a) * of[1] + (c - a) * of[2];
        let n = on.surface.normal(at.x, at.y)?.get();
        let n = match on.sense {
            Sense::Forward => n,
            Sense::Reversed => -n,
        };
        Some((on.surface.point(at.x, at.y), n))
    }

    /// Where a corner of `self` and one of `o` face each other
    /// across the least open space under `reach`; `same` when `o` is
    /// `self`. Both corners are on the faces and their normals are the
    /// faces' own, so what it finds is there; what it doesn't may be too.
    fn faced(&self, o: &Side<'_>, same: bool, reach: f64) -> Option<Across> {
        if self.nodes.is_empty() || o.nodes.is_empty() {
            return None;
        }
        let (off, loose) = (self.off + o.off, self.loose + o.loose);
        let mut best: Option<Across> = None;
        let mut stack = vec![(0, 0)];
        while let Some((i, j)) = stack.pop() {
            if self.stopped() {
                break;
            }
            let (a, b) = (&self.nodes[i], &o.nodes[j]);
            if !a.may_face(b, best.map_or(reach, |x| x.wide), off) {
                continue;
            }
            match (a.kids, b.kids) {
                (None, None) => {
                    let of = |s: &Side, r: [usize; 2]| -> Vec<(Point3, Vector3)> {
                        let own = s.pieces[r[0]..r[1]].iter();
                        own.flat_map(|p| p.points.into_iter().zip(p.normals))
                            .collect()
                    };
                    for (p, m) in of(self, a.range) {
                        for (q, n) in of(o, b.range) {
                            let Some(wide) = across([p, q], [m, n]) else {
                                continue;
                            };
                            let wide = wide + loose;
                            if wide < best.map_or(reach, |x| x.wide) {
                                let points = [p, q];
                                best = Some(Across { points, wide });
                            }
                        }
                    }
                }
                (Some([p, q]), Some(_)) if same && i == j => {
                    stack.extend([(q, q), (p, q), (p, p)]);
                }
                (Some([p, q]), None) => stack.extend([(q, j), (p, j)]),
                (None, Some([p, q])) => stack.extend([(i, q), (i, p)]),
                (Some([p, q]), Some([r, s])) => {
                    stack.extend([(q, s), (q, r), (p, s), (p, r)]);
                }
            }
        }
        best
    }
}

impl Node {
    /// The node of `pieces[range]` and those under it, put in `out`: its
    /// place there.
    fn split(pieces: &mut [Piece], range: [usize; 2], out: &mut Vec<Node>) -> usize {
        let own = &mut pieces[range[0]..range[1]];
        let points = || own.iter().flat_map(|p| p.points);
        let lo = points().reduce(|a, b| Point3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)));
        let hi = points().reduce(|a, b| Point3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)));
        let (lo, hi) = (lo.expect("never empty"), hi.expect("never empty"));
        let at = out.len();
        out.push(Node {
            lo,
            hi,
            axis: Vector3::ZERO,
            half: PI,
            range,
            kids: None,
        });
        if own.len() <= LEAF {
            let (axis, half) = cone(own.iter().map(|p| {
                // Within its turn of each corner's normal.
                (p.normals[0], p.turn.unwrap_or(PI))
            }));
            (out[at].axis, out[at].half) = (axis, half);
            return at;
        }
        let d = hi - lo;
        let along = |p: &Piece| {
            let of = |p: Point3| match (d.x >= d.y && d.x >= d.z, d.y >= d.z) {
                (true, _) => p.x,
                (_, true) => p.y,
                _ => p.z,
            };
            p.points.map(of).iter().sum::<f64>()
        };
        own.sort_by(|a, b| along(a).total_cmp(&along(b)));
        let mid = range[0] + own.len() / 2;
        let p = Node::split(pieces, [range[0], mid], out);
        let q = Node::split(pieces, [mid, range[1]], out);
        let (axis, half) = cone([p, q].iter().map(|k| (out[*k].axis, out[*k].half)));
        out[at].axis = axis;
        out[at].half = half;
        out[at].kids = Some([p, q]);
        at
    }

    /// Whether a piece of `self` and one of `o` may face each other within
    /// `reach`, both surfaces within `off` of their triangles.
    fn may_face(&self, o: &Node, reach: f64, off: f64) -> bool {
        let gap = |a: f64, b: f64, c: f64, d: f64| (c - b).max(a - d).max(0.0);
        let apart = Vector3::new(
            gap(self.lo.x, self.hi.x, o.lo.x, o.hi.x),
            gap(self.lo.y, self.hi.y, o.lo.y, o.hi.y),
            gap(self.lo.z, self.hi.z, o.lo.z, o.hi.z),
        );
        if apart.length() > (reach + off) * (1.0 + SLACK) {
            return false;
        }
        let most = angle(self.axis, o.axis) + self.half + o.half;
        most >= LEAST - SLACK && self.looks_at(o, off) && o.looks_at(self, off)
    }

    /// Whether some point of `o` may be in front of a piece of `self`.
    fn looks_at(&self, o: &Node, off: f64) -> bool {
        let (near, far) = (o.lo - self.hi, o.hi - self.lo);
        let most = |n: f64, a: f64, b: f64| (n * a).max(n * b);
        let along = most(self.axis.x, near.x, far.x)
            + most(self.axis.y, near.y, far.y)
            + most(self.axis.z, near.z, far.z);
        let long = Vector3::new(
            near.x.abs().max(far.x.abs()),
            near.y.abs().max(far.y.abs()),
            near.z.abs().max(far.z.abs()),
        );
        // A normal's end is no farther from the axis's than its angle.
        along + self.half * (long.length() + off) + off >= 0.0
    }
}

/// Nothing less far apart than this, radians, 118 degrees, is reported.
const LEAST: f64 = 118.0 * PI / 180.0;

/// Nothing at least this far apart, 120 degrees, is let go.
const MOST: f64 = 2.0 * std::f64::consts::FRAC_PI_3;

/// Rounding's share of the tests on boxes and cones.
const SLACK: f64 = 1e-9;

/// A cone that holds `all`, each an axis and a half-angle.
fn cone(all: impl Iterator<Item = (Vector3, f64)> + Clone) -> (Vector3, f64) {
    let sum = all.clone().fold(Vector3::ZERO, |s, (a, _)| s + a);
    let Some(axis) = sum.normalize().map(|a| a.get()) else {
        return (Vector3::ZERO, PI);
    };
    let half = all.map(|(a, h)| angle(axis, a) + h).fold(0.0, f64::max);
    (axis, (half + SLACK).min(PI))
}

/// The angle between two directions; none for no direction, whose cone
/// holds every one.
fn angle(m: Vector3, n: Vector3) -> f64 {
    ryukei::math::atan2(m.cross(n).length(), m.dot(n))
}

impl Piece {
    /// Whether somewhere on `self` and `o` a normal may point across open
    /// space at the other's, where either surface is within `off` of its
    /// triangle, both together.
    fn may_face(&self, o: &Piece, off: f64, least: f64) -> bool {
        let (Some(a), Some(b)) = (self.turn, o.turn) else {
            return true;
        };
        // Each normal is within its turn of every corner's.
        let (_, nearest) = ryukei::math::sin_cos((least - a - b - SLACK).max(0.0));
        let opposed = |m: &Vector3| o.normals.iter().all(|n| m.dot(*n) <= nearest + SLACK);
        if !self.normals.iter().all(opposed) {
            return false;
        }
        // The other has to be out in front of it: of all its corners, and
        // so of all its points.
        self.looks_at(o, a, off) && o.looks_at(self, b, off)
    }

    /// Whether nowhere on `self` and `o` is what `ask` asks for.
    fn passes(&self, o: &Piece, ask: Ask, off: f64) -> bool {
        if !self.may_face(o, off, MOST) {
            return true;
        }
        let ways: [Vector3; 9] = std::array::from_fn(|k| o.points[k / 3] - self.points[k % 3]);
        // They are no nearer than along any one direction: the middles'.
        let middle = ways.iter().fold(Vector3::ZERO, |s, w| s + *w);
        let near = middle.normalize().map_or(0.0, |d| {
            let along = ways.iter().map(|w| w.dot(d.get()));
            along.fold(f64::INFINITY, f64::min)
        });
        let near = near.max(0.0) - off;
        if near > ask.reach * (1.0 + SLACK) {
            return true;
        }
        let (Some(a), Some(b)) = (self.turn, o.turn) else {
            return false;
        };
        // How far a normal's end may be from each corner's normal's.
        let [ta, tb] = [a, b].map(|t| 2.0 * ryukei::math::sin(t.min(PI) / 2.0));
        let least = ask.square(near.max(ask.apart));
        let [both, one] = least.map(|l| l * (1.0 - SLACK));
        // The most the way across can go along a normal.
        let along = |n: &Vector3, sign: f64, turn: f64| {
            let of = |d: &Vector3| sign * d.dot(*n) + turn * (d.length() + off);
            ways.iter().map(of).fold(f64::NEG_INFINITY, f64::max) + off
        };
        // The least of what each corner's normal says.
        let all = |s: &Piece, sign: f64, turn: f64| {
            let of = s.normals.iter().map(|n| along(n, sign, turn));
            of.fold(f64::INFINITY, f64::min)
        };
        let (m, n) = (all(self, 1.0, ta), all(o, -1.0, tb));
        m.min(n) < both || m.max(n) < one
    }

    /// Whether its triangle and `o`'s are within `d` of each other.
    fn within(&self, o: &Piece, d: f64) -> bool {
        let one = |p: &Piece| MeshTree::new(vec![p.points]);
        one(self).any_within(&one(o), d)
    }

    /// The side to cut to tell most of it and `o`, by the corner it starts
    /// at, and how much it matters: how far the normal turns along it, and
    /// how much of it goes along either normal or the way across. Along a
    /// slot, square to all three, it hardly does.
    fn worst(&self, o: &Piece) -> (usize, f64) {
        let across = self.middle() - o.middle();
        let apart = across.length().max(CLOSE);
        let of = |k: usize| {
            let j = (k + 1) % 3;
            let side = self.points[j] - self.points[k];
            let long = side.length();
            // One of no length, at a pole, has no middle to be cut at.
            if long <= 0.1 * CLOSE {
                return (k, 0.0);
            }
            let turn = self.bend.map_or(0.0, |b| {
                let d = self.uv[j] - self.uv[k];
                b.turn[0] * d.x.abs() + b.turn[1] * d.y.abs()
            });
            let along = side.dot(self.normals[0]).abs()
                + side.dot(o.normals[0]).abs()
                + side.dot(across).abs() / apart;
            let aside = long / apart;
            (k, turn + along / apart + ASIDE * aside * aside)
        };
        [of(1), of(2)]
            .into_iter()
            .fold(of(0), |m, x| if x.1 > m.1 { x } else { m })
    }

    /// How much of each corner the triangle's place nearest `p` is.
    fn nearest(&self, p: Point3) -> [f64; 3] {
        let [a, b, c] = self.points;
        let n = (b - a).cross(c - a);
        let part = |q: Point3, r: Point3| (q - p).cross(r - p).dot(n);
        let of = [part(b, c), part(c, a), part(a, b)];
        let all: f64 = of.iter().sum();
        if all > 0.0 && of.iter().all(|x| *x >= 0.0) {
            return of.map(|x| x / all);
        }
        // Else it is on a side.
        let side = |k: usize| {
            let (q, r) = (self.points[k], self.points[(k + 1) % 3]);
            let d = r - q;
            let long = d.dot(d);
            let along = if long > 0.0 {
                ((p - q).dot(d) / long).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut of = [0.0; 3];
            (of[k], of[(k + 1) % 3]) = (1.0 - along, along);
            ((q + d * along - p).length(), of)
        };
        let least = |a: (f64, [f64; 3]), b: (f64, [f64; 3])| if b.0 < a.0 { b } else { a };
        least(least(side(0), side(1)), side(2)).1
    }

    fn middle(&self) -> Point3 {
        let [a, b, c] = self.points;
        a + ((b - a) + (c - a)) * (1.0 / 3.0)
    }

    /// Whether some point of `o` may be in front of `self`, whose normal
    /// turns by `turn`.
    fn looks_at(&self, o: &Piece, turn: f64, off: f64) -> bool {
        let (sin, _) = ryukei::math::sin_cos(turn.min(std::f64::consts::FRAC_PI_2));
        let front = |n: &Vector3| {
            let all = self
                .points
                .iter()
                .flat_map(|p| o.points.iter().map(move |q| *q - *p));
            all.fold(f64::NEG_INFINITY, |m, d| {
                // The normal's turn tips it by no more than the distance's
                // share of it.
                m.max(d.dot(*n) + 2.0 * sin * (d.length() + off))
            })
        };
        self.normals.iter().all(|n| front(n) + off > 0.0)
    }
}

/// `p` moved along `way`, a direction, to the height of the origin.
fn level(p: Point3, way: Vector3) -> Point3 {
    p - way * (p - Point3::ORIGIN).dot(way)
}

/// How long a triangle's longest side is.
fn longest(t: &[Point3; 3]) -> f64 {
    let of = |k: usize| (t[(k + 1) % 3] - t[k]).length();
    of(0).max(of(1)).max(of(2))
}

/// How wide a slot is whose sides are at `p` and `q`, with the outward
/// normals `m` and `n` there, at most; none when they don't face each other.
///
/// The way across over its cosine with a side's normal is the diameter of
/// the largest ball that touches that side there with the other place not
/// inside it: the widest tool that can cut it. A tool has to cut both, so
/// it is the lesser of the two, of the normal nearest the way across.
fn across([p, q]: [Point3; 2], [m, n]: [Vector3; 2]) -> Option<f64> {
    let d = q - p;
    let l = d.length();
    let (a, b) = (m.dot(d), -n.dot(d));
    let facing = a.min(b) >= NEARLY_GLANCING * l && m.dot(n) <= NEARLY;
    (l > 0.0 && facing).then(|| l * l / a.max(b))
}

/// A triangle's box of parameters.
fn ranges(uv: &[Point2; 3]) -> [[f64; 2]; 2] {
    let range = |of: fn(&Point2) -> f64| {
        let all = uv.iter().map(of);
        let lo = all.clone().fold(f64::INFINITY, f64::min);
        [lo, all.fold(f64::NEG_INFINITY, f64::max)]
    };
    [range(|p| p.x), range(|p| p.y)]
}

impl On<'_> {
    /// The least radius it is hollow by at `uv`, towards its outward normal,
    /// without limit where it doesn't bend that way; none at a pole, which
    /// has no one way round.
    fn hollow(&self, uv: Point2) -> Option<f64> {
        let bends = self.surface.principal_curvatures(uv.x, uv.y)?;
        let most = match self.sense {
            Sense::Forward => bends.k1,
            Sense::Reversed => -bends.k2,
        };
        Some(if most > 0.0 {
            1.0 / most
        } else {
            f64::INFINITY
        })
    }

    /// The face's parameters in the middle of an edge's stretch of its rim,
    /// near `at`: by Newton's method, so in the same turn of a round one.
    fn rim(&self, edge: EdgeId, [a, b]: [f64; 2], at: Point2) -> Option<Point2> {
        let edge = self.body.edge(edge)?;
        let p = self.body.curve(edge.curve)?.point(0.5 * (a + b));
        let near = edge.tolerance.get() + LINEAR_RESOLUTION;
        let mut uv = at;
        for _ in 0..12 {
            let e = self.surface.eval(uv.x, uv.y);
            let d = p - e.point;
            let (uu, vv, cross) = (e.du.dot(e.du), e.dv.dot(e.dv), e.du.dot(e.dv));
            let det = uu * vv - cross * cross;
            if det <= 1e-12 * uu * vv {
                return None;
            }
            let (x, y) = (d.dot(e.du), d.dot(e.dv));
            let step = Point2::new((x * vv - y * cross) / det, (y * uu - x * cross) / det);
            // As near as the surface comes to it.
            let moved = (e.du * step.x + e.dv * step.y).length();
            if moved <= 0.1 * LINEAR_RESOLUTION {
                return (d.length() <= near).then_some(uv);
            }
            uv = Point2::new(uv.x + step.x, uv.y + step.y);
        }
        None
    }
}

impl Bend {
    /// That of `surface` over a triangle's box and as far as the face goes
    /// `past` it; none when no bound is known.
    fn of(surface: &Surface, uv: &[Point2; 3], past: f64) -> Option<Bend> {
        // Twice what it takes where the triangle begins.
        let e = surface.eval(uv[0].x, uv[0].y);
        let area = e.du.cross(e.dv).length();
        let wide = [e.dv, e.du].map(|d| 2.0 * d.length() / area);
        let grown = |k: usize, [lo, hi]: [f64; 2]| {
            let by = if past > 0.0 { wide[k] * past } else { 0.0 };
            [lo - by, hi + by]
        };
        let [u, v] = ranges(uv);
        let all = [grown(0, u), grown(1, v)];
        if !all.iter().flatten().all(|x| x.is_finite()) {
            return None;
        }
        let b = surface.derivative_bound(all);
        let turn = match surface {
            Surface::Plane(_) => [0.0, 0.0],
            Surface::Cylinder(_) | Surface::Cone(_) => [1.0, 0.0],
            Surface::Sphere(_) | Surface::Torus(_) => [1.0, 1.0],
            _ => [b.turn_u, b.turn_v],
        };
        let second = [b.duu, b.duv, b.dvv];
        let known = turn.iter().chain(&second).all(|x| x.is_finite());
        known.then_some(Bend { turn, second, wide })
    }

    /// The sides of a triangle's box, and as far as the face goes `past` it.
    fn sides(&self, uv: &[Point2; 3], past: f64) -> [f64; 2] {
        let [u, v] = ranges(uv);
        let grown = |k: usize, [lo, hi]: [f64; 2]| match past > 0.0 {
            true => hi - lo + 2.0 * self.wide[k] * past,
            false => hi - lo,
        };
        [grown(0, u), grown(1, v)]
    }

    /// How far its normal turns over a triangle in the box and `past` it.
    fn turned(&self, uv: &[Point2; 3], past: f64) -> f64 {
        let [u, v] = self.sides(uv, past);
        self.turn[0] * u + self.turn[1] * v
    }

    /// How far it may be from the flat triangle between its points at `uv`,
    /// each place from its own, and as far as the face goes `past` it from
    /// the triangle's plane. By Taylor's theorem from there to the three
    /// corners, whose mean square distance along either parameter is at most
    /// a quarter of the box's side squared.
    fn bulge(&self, uv: &[Point2; 3], past: f64) -> f64 {
        let [u, v] = self.sides(uv, past);
        let [a, b, c] = self.second;
        (a * u * u + 2.0 * b * u * v + c * v * v) / 8.0
    }
}

/// The lesser of two bounds, or the only one.
fn least(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// A triangle's least height.
fn thinnest(t: &[Point3; 3]) -> f64 {
    let [a, b, c] = *t;
    let most = (b - a).length().max((c - b).length()).max((a - c).length());
    if most == 0.0 {
        return 0.0;
    }
    (b - a).cross(c - a).length() / most
}

/// A face's vertices.
fn vertices(body: &Body, f: FaceId) -> BTreeSet<VertexId> {
    body.face_loops(f)
        .flat_map(|l| body.loop_fins(l))
        .filter_map(|x| body.edge(body.fin(x)?.edge))
        .flat_map(|e| [e.start, e.end])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rebuild::Built;
    use ryu_session::job::Job;
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::geom::{Frame, KnotVector, NurbsSurface, Plane};
    use ryukei::mesh::{MeshParams, tessellate};
    use ryukei::name::OpKey;
    use ryukei::primitive::{block, cylinder, sphere};
    use std::sync::Arc;

    /// Small triangles about `at`, over a box `wide` across, their normals
    /// about `way`, each turned by up to `lean`.
    fn side(seed: &mut u64, at: Point3, wide: f64, way: Vector3, lean: f64) -> Side<'static> {
        let mut next = || {
            *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (*seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5
        };
        let pieces = (0..60)
            .map(|k| {
                let mut v = |w: f64| Vector3::new(next() * w, next() * w, next() * w);
                let mid = at + v(wide);
                let points = [0; 3].map(|_| mid + v(1e-3));
                let normals = [0; 3].map(|_| (way + v(lean)).normalize().unwrap().get());
                // One in twenty may point any way.
                let turn = (k % 20 != 0 || lean < 0.1).then_some(0.05);
                Piece {
                    points,
                    uv: [Point2::ORIGIN; 3],
                    normals,
                    turn,
                    off: 1e-5,
                    rim: [Rim::Within; 3],
                    bend: None,
                }
            })
            .collect();
        Side::new(None, pieces, 1e-5, 0.0)
    }

    #[test]
    fn groups_let_go_only_what_every_pair_lets_go() {
        let mut seed = 7;
        let (mut faced, mut clear) = (0, 0);
        for n in 0..600 {
            let away = 0.012 * f64::from(n % 5) / 4.0;
            let lean = [0.05, 0.8, 2.0][n as usize % 3];
            let back = match n % 4 {
                0 => Vector3::new(0.0, 0.0, 1.0),
                1 => Vector3::new(1.0, 0.0, 0.0),
                _ => Vector3::new(0.0, 0.0, -1.0),
            };
            let up = Vector3::new(0.0, 0.0, 1.0);
            let a = side(&mut seed, Point3::new(0.0, 0.0, 0.0), 6e-3, up, lean);
            let b = side(&mut seed, Point3::new(0.0, 0.0, away), 6e-3, back, lean);
            for (p, q, same, reach) in [(&a, &b, false, 3e-3), (&a, &a, true, 1e-3)] {
                let off = p.off + q.off;
                let every = p.pieces.iter().enumerate().any(|(i, x)| {
                    q.pieces.iter().enumerate().any(|(j, y)| {
                        !(same && i == j) && x.may_face(y, off, LEAST) && x.within(y, reach + off)
                    })
                });
                assert_eq!(p.may_face(q, same, reach).is_some(), every, "{n} {same}");
                *if every { &mut faced } else { &mut clear } += 1;
            }
        }
        assert!(faced > 100 && clear > 100, "{faced} {clear}");
    }

    /// Whatever walks or cuts pieces looks at the cancel first, so once there
    /// is one none of them takes another step.
    #[test]
    fn a_cancel_stops_every_walk_and_cut() {
        static STOP: AtomicBool = AtomicBool::new(false);
        let mut seed = 3;
        let up = Vector3::new(0.0, 0.0, 1.0);
        let at = |z| Point3::new(0.0, 0.0, z);
        let mut a = side(&mut seed, at(0.0), 6e-3, up, 0.05);
        let mut b = side(&mut seed, at(4e-3), 6e-3, up * -1.0, 0.05);
        (a.stop, b.stop) = (Some(&STOP), Some(&STOP));
        let ask = Ask {
            reach: 8e-3,
            apart: 0.0,
            nearest: false,
            cuts: 64,
        };
        let cuts = |a: &Side<'_>| {
            let mut left = ask.cuts;
            let far = Ask { reach: 1e-9, ..ask };
            let told = a.pinches(&b, [&a.pieces[0], &b.pieces[0]], far, &mut left);
            (matches!(told, Pinch::Maybe), left)
        };
        let went = |a: &Side<'_>| {
            let same = [
                a.faced(&b, false, ask.reach).is_some(),
                !a.facing(&b, false, ask).is_empty(),
                matches!(a.pinch(&b, false, ask), Pinch::Here(_)),
            ];
            (same, !a.places(&b, false, ask.reach, &FIRST).0.is_empty())
        };
        // Pieces of no face have no places on it.
        assert_eq!(went(&a), ([true; 3], false));
        assert!(cuts(&a).1 > 0);
        STOP.store(true, Ordering::SeqCst);
        assert_eq!(went(&a), ([false; 3], false));
        // Nothing is let go: it is as if the cuts had run out.
        assert_eq!(cuts(&a), (true, 0));
        assert!(matches!(a.pinch(&b, false, ask), Pinch::Maybe));
        assert!(a.may_face(&b, false, 1e-9).is_some());
    }

    /// A free-form face whose bend can't be told by its pole: cutting there
    /// runs out of cuts, and what ran out of them isn't let go. A plane in
    /// its place is told, by as many.
    #[test]
    fn cuts_that_tell_no_bend_run_out_and_let_nothing_go() {
        let at = |x: f64, y: f64, z: f64| Point3::new(x, y, z);
        let ends = [at(0.0, 0.0, 0.0), at(0.0, 4e-3, 0.0), at(4e-3, 0.0, 0.0)];
        let knots = || KnotVector::clamped(1, &[0.0, 1.0], &[2, 2]).unwrap();
        let poled = vec![ends[0], ends[1], ends[2], ends[2]];
        let poled = NurbsSurface::new([knots(), knots()], poled, None).unwrap();
        let poled = Surface::Nurbs(Arc::new(poled));
        let flat = Surface::Plane(Plane::new(Frame::WORLD));
        let (body, _) = block(OpKey(1), 1e-2, 1e-2, 1e-2, &Rigid::IDENTITY).unwrap();
        let up = Vector3::new(0.0, 0.0, 1.0);
        let piece = |points: [Point3; 3], uv: [Point2; 3], turn| Piece {
            points,
            uv,
            normals: [up * -1.0; 3],
            turn,
            off: 0.0,
            rim: [Rim::Within; 3],
            bend: None,
        };
        let side = |surface: &Surface, uv: [[f64; 2]; 3]| {
            let on = On {
                body: &body,
                face: body.faces().next().unwrap(),
                surface,
                sense: Sense::Reversed,
            };
            // Which way it looks isn't known until it is cut.
            let uv = uv.map(|[u, v]| Point2::new(u, v));
            let a = Side::new(Some(on), vec![piece(ends, uv, None)], 0.0, 0.0);
            // One above looks down at its back: they only pass each other,
            // which nothing but the way the first looks can show.
            let over = ends.map(|p| p + up * 1e-3);
            let over = piece(over, [Point2::ORIGIN; 3], Some(0.0));
            let b = Side::new(None, vec![over], 0.0, 0.0);
            let ask = Ask {
                reach: 3e-3,
                apart: 0.0,
                nearest: false,
                cuts: 200,
            };
            let mut left = ask.cuts;
            let told = a.pinches(&b, [&a.pieces[0], &b.pieces[0]], ask, &mut left);
            (told, a.pinch(&b, false, ask), left)
        };
        let (told, all, left) = side(&flat, [[0.0, 0.0], [0.0, 4e-3], [4e-3, 0.0]]);
        assert!(matches!((told, all), (Pinch::No, Pinch::No)) && left > 100);
        let (told, all, left) = side(&poled, [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0]]);
        assert!(matches!((told, all), (Pinch::Maybe, Pinch::Maybe)));
        // It was the cuts that ran out, not the pieces that got small.
        assert_eq!(left, 0);
    }

    /// Two faces that a finished search shows to be too far apart for a slot
    /// aren't let go by one that ran out of work.
    #[test]
    fn a_search_that_runs_out_of_work_lets_nothing_go() {
        // A tube 6 mm thick. Two flat faces would be told in closed form.
        let down = Rigid::translation(Vector3::new(0.0, 0.0, -1e-3));
        let (post, _) = cylinder(OpKey(1), 9e-3, 1e-2, &Rigid::IDENTITY).unwrap();
        let (bore, _) = cylinder(OpKey(2), 3e-3, 2e-2, &down).unwrap();
        let tool = Tool {
            key: ToolKey(1),
            body: &bore,
            place: Rigid::IDENTITY,
        };
        let (body, _) = boolean(OpKey(3), BooleanOp::Subtract, &post, &[tool]).unwrap();
        let built = Built {
            body,
            journal: Default::default(),
            origins: Default::default(),
            hash: String::new(),
            reference: false,
            moved: None,
        };
        let job = Job::default();
        let round = |f: &FaceId| {
            let face = built.body.face(*f).unwrap();
            let surface = built.body.surface(face.surface);
            matches!(surface, Some(Surface::Cylinder(_)))
        };
        let two: Vec<FaceId> = built.body.faces().filter(round).collect();
        let two = [two[0], two[1]];
        for (nearest, clear) in [(NEAREST, true), (1, false)] {
            let mut at = At::new(&built, &job, String::new());
            at.nearest = nearest;
            let sides = at.sides(&[two]).unwrap();
            let told = at.measured(two, &sides, 3e-3).unwrap();
            assert_eq!(matches!(told, Told::Clear), clear, "{nearest}");
            assert_eq!(matches!(told, Told::Unsure), !clear, "{nearest}");
        }
    }

    /// Every place on a face is as near one of its pieces as they say, and
    /// its normal within their turn, whole or cut, up to the rim and past
    /// the mesh's sides there.
    #[test]
    fn pieces_hold_their_face_to_its_rim() {
        let at = |x: f64, y: f64, z: f64| Rigid::translation(Vector3::new(x, y, z));
        let (plate, _) = cylinder(OpKey(1), 5e-3, 2e-3, &at(0.0, 0.0, 0.0)).unwrap();
        let (bore, _) = cylinder(OpKey(2), 3e-3, 9e-3, &at(3e-3, 1e-3, -4e-3)).unwrap();
        let (ball, _) = sphere(OpKey(3), 2e-3, &at(-2e-3, -2e-3, 2.7e-3)).unwrap();
        let tools = [(1, &bore), (2, &ball)].map(|(k, body)| Tool {
            key: ToolKey(k),
            body,
            place: Rigid::IDENTITY,
        });
        let (body, _) = boolean(OpKey(4), BooleanOp::Subtract, &plate, &tools).unwrap();
        // Coarse, so that a chord is far from its arc.
        let (chord, most) = (4e-4, 0.8);
        let mesh = tessellate(&body, &MeshParams::new(chord, most)).unwrap();
        let along = alongs(&mesh);
        let mut seed = 5u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        let (mut asked, mut past) = (0, 0);
        for f in &mesh.faces {
            let of = (&mesh, &along, f);
            let (face, side) = Side::meshed(&body, of, (chord, most), None).unwrap();
            let on = side.of.unwrap();
            let mut pieces = side.pieces.clone();
            for round in 0..4 {
                let known = pieces.iter().all(|p| super::past(&p.rim).is_some());
                assert!(known, "{face:?}");
                let all = pieces.iter().flat_map(|p| p.uv);
                let lo = all
                    .clone()
                    .fold([f64::MAX; 2], |m, p| [m[0].min(p.x), m[1].min(p.y)]);
                let hi = all.fold([f64::MIN; 2], |m, p| [m[0].max(p.x), m[1].max(p.y)]);
                for _ in 0..400 {
                    // Most of them near the box's sides, where rims are.
                    let far = |t: f64| t + 0.02 * (2.0 * t - 1.0);
                    let [u, v] = [0, 1].map(|k| lo[k] + (hi[k] - lo[k]) * far(next()));
                    let place = point_in_face(&body, face, Point2::new(u, v));
                    if !matches!(place, Ok(Place::Inside)) {
                        continue;
                    }
                    let p = on.surface.point(u, v);
                    let n = on.surface.normal(u, v).unwrap().get();
                    let n = match on.sense {
                        Sense::Forward => n,
                        Sense::Reversed => -n,
                    };
                    let mut bare = false;
                    let held = pieces.iter().any(|x| {
                        let there = MeshTree::new(vec![x.points]);
                        let here = MeshTree::new(vec![[p; 3]]);
                        let d = there.nearest(&here).unwrap().distance;
                        bare |= d <= x.off;
                        let turn = x.turn.unwrap_or(PI) + 1e-9;
                        d <= x.off && x.normals.iter().all(|m| angle(*m, n) <= turn)
                    });
                    assert!(held, "{face:?} round {round} at {u} {v}: near one {bare}");
                    asked += 1;
                }
                past += pieces
                    .iter()
                    .filter(|p| super::past(&p.rim) > Some(1e-6))
                    .count();
                let cut = |p: &Piece| side.cut(p, p.worst(p).0).0;
                pieces = pieces.iter().flat_map(cut).collect();
            }
        }
        assert!(asked > 2000 && past > 20, "{asked} {past}");
    }

    /// Walls that go straight one way, round and flat, hollow and not, at
    /// random: where the cross-section shows that they are no slot's sides,
    /// none of many places on them is one.
    #[test]
    fn a_cross_section_lets_go_only_what_no_two_places_say_otherwise() {
        let mut seed = 23u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        let turn = Vector3::new(0.3, -0.5, 0.8).normalize().unwrap();
        let pose = Rigid::rotation(turn, 0.9);
        let post = |r: f64, high: f64, at: [f64; 3]| {
            let to = Rigid::translation(Vector3::new(at[0], at[1], at[2]));
            cylinder(OpKey(1), r, high, &pose.then_after(&to))
                .unwrap()
                .0
        };
        let (reach, mut counts) = (3e-3, [0; 3]);
        for n in 0..60 {
            let (r, q) = (1e-3 + 2e-3 * next(), 1e-3 + 3e-3 * next());
            // A bore with a post in it, or two posts, each some way along.
            let apart = if n % 2 == 0 {
                (q - 0.3e-3) * next()
            } else {
                r + q + 4e-3 * next()
            };
            let one = post(r, 9e-3 * next() + 1e-3, [apart, 0.0, 1e-3 + 6e-3 * next()]);
            let other = match n % 2 {
                0 => {
                    let tool = post(q, 12e-3, [0.0, 0.0, -1e-3]);
                    let tools = [Tool {
                        key: ToolKey(1),
                        body: &tool,
                        place: Rigid::IDENTITY,
                    }];
                    let block = post(q + 2e-3, 8e-3, [0.0, 0.0, 0.0]);
                    boolean(OpKey(2), BooleanOp::Subtract, &block, &tools)
                        .unwrap()
                        .0
                }
                _ => post(q, 8e-3, [0.0, 0.0, 0.0]),
            };
            let sides = |body: &Body| -> Vec<FaceId> {
                let round = |f: &FaceId| {
                    matches!(
                        body.surface(body.face(*f).unwrap().surface),
                        Some(Surface::Cylinder(_))
                    )
                };
                body.faces().filter(round).collect()
            };
            let mesh = |b: &Body| tessellate(b, &MeshParams::new(1e-5, 0.3)).unwrap();
            let (m, k) = (mesh(&one), mesh(&other));
            let (am, ak) = (alongs(&m), alongs(&k));
            for f in sides(&one) {
                for g in sides(&other) {
                    let of = |b, m, a, f| {
                        let mesh: &BodyMesh = m;
                        let face = mesh.faces.iter().find(|x| x.face == f).unwrap();
                        Side::meshed(b, (mesh, a, face), (1e-5, 0.3), None)
                            .unwrap()
                            .1
                    };
                    let (a, b) = (of(&one, &m, &am, f), of(&other, &k, &ak, g));
                    let ask = Ask {
                        reach,
                        apart: 0.0,
                        nearest: false,
                        cuts: CUTS[0],
                    };
                    let way = a.straight(&b).expect("they go one way");
                    let (x, y) = (a.leveled(way).unwrap(), b.leveled(way).unwrap());
                    let clear = matches!(x.pinch(&y, false, ask), Pinch::No);
                    // The same places at every height each face has.
                    let mut places = |s: &Side<'_>| -> Vec<(Point3, Vector3)> {
                        let mut out = Vec::new();
                        for p in &s.pieces {
                            for _ in 0..6 {
                                let (i, j) = (next(), next());
                                let (i, j) = if i + j > 1.0 {
                                    (1.0 - i, 1.0 - j)
                                } else {
                                    (i, j)
                                };
                                let uv =
                                    p.uv[0] + (p.uv[1] - p.uv[0]) * i + (p.uv[2] - p.uv[0]) * j;
                                let on = s.of.unwrap();
                                let n = on.surface.normal(uv.x, uv.y).unwrap().get();
                                let n = if on.sense == Sense::Forward { n } else { -n };
                                out.push((on.surface.point(uv.x, uv.y), n));
                            }
                        }
                        out
                    };
                    let (ps, qs) = (places(&a), places(&b));
                    let slot = ps.iter().any(|(p, m)| {
                        qs.iter().any(|(q, n)| {
                            let d = *q - *p;
                            let (l, i, j) = (d.length(), m.dot(d), -n.dot(d));
                            m.dot(*n) <= FACING
                                && i.min(j) >= GLANCING * l
                                && l * l <= reach * i.max(j)
                        })
                    });
                    assert!(!(clear && slot), "{n}: {f:?} {g:?}");
                    counts[0] += usize::from(clear);
                    counts[1] += usize::from(slot);
                    counts[2] += usize::from(!clear && !slot);
                }
            }
        }
        assert!(counts[0] > 10 && counts[1] > 10, "{counts:?}");
    }

    /// Two flat patches at random: what is found is there, and where many
    /// places are asked, none is a slot's when it is proven that none is.
    #[test]
    fn patches_only_pass_each_other_when_no_two_places_say_otherwise() {
        let mut seed = 11u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5
        };
        let reach = 3e-3;
        let (mut counts, mut nearest) = ([0; 3], [0; 2]);
        for n in 0..1500 {
            let mut patch = |facing: f64| {
                let lean = [0.0, 0.3, 1.5][n % 3];
                let way = Vector3::new(next() * lean, next() * lean, facing);
                let w = way.normalize().unwrap().get();
                let u = w
                    .cross(Vector3::new(1.0, 0.0, 0.0))
                    .normalize()
                    .unwrap()
                    .get();
                let v = w.cross(u);
                let mid = Point3::new(next(), next(), next()) - Point3::ORIGIN;
                let mid = Point3::ORIGIN + mid * 8e-3;
                let (a, b) = (1e-3 + 2e-3 * next().abs(), 1e-3 + 2e-3 * next().abs());
                (mid, u * a, v * b, w)
            };
            let (p, q) = (patch(1.0), patch(-1.0));
            let side = |(m, u, v, w): (Point3, Vector3, Vector3, Vector3)| {
                let c = [m - u - v, m + u - v, m + u + v, m - u + v];
                let piece = |t: [usize; 3]| Piece {
                    points: t.map(|k| c[k]),
                    uv: [Point2::ORIGIN; 3],
                    normals: [w; 3],
                    turn: Some(0.0),
                    off: 0.0,
                    rim: [Rim::Within; 3],
                    bend: None,
                };
                Side::new(None, vec![piece([0, 1, 2]), piece([0, 2, 3])], 0.0, 0.0)
            };
            let (a, b) = (side(p), side(q));
            let ways = || {
                let at = |(m, u, v, _): (Point3, Vector3, Vector3, Vector3), k: i32| {
                    let on = |k: i32| f64::from(k) / 4.0 - 1.0;
                    m + u * on(k % 9) + v * on(k / 9)
                };
                (0..81).flat_map(move |k| (0..81).map(move |l| at(q, l) - at(p, k)))
            };
            let along = |d: &Vector3| [p.3.dot(*d), -q.3.dot(*d)].map(|x| x / d.length());
            let square = |d: &Vector3| along(d).into_iter().fold(1.0, f64::min);
            let wide = |d: &Vector3| d.length() / along(d).into_iter().fold(0.0, f64::max);
            let mut ask = Ask {
                reach,
                apart: 0.0,
                nearest: false,
                cuts: CUTS[0],
            };
            let pinch = a.pinch(&b, false, ask);
            let clear = matches!(pinch, Pinch::No);
            let slot = p.3.dot(q.3) <= FACING
                && ways().any(|d| square(&d) >= GLANCING && wide(&d) <= reach);
            assert!(!(clear && slot), "{n}");
            // Nor where the two are nearest.
            let near = ways().map(|d| d.length()).fold(f64::INFINITY, f64::min);
            (ask.reach, ask.nearest) = (near * (1.0 + 1e-9), true);
            let passed = matches!(a.pinch(&b, false, ask), Pinch::No);
            let faces = p.3.dot(q.3) <= FACING
                && ways().any(|d| d.length() <= near && square(&d) >= GLANCING);
            assert!(!(passed && faces), "{n}");
            nearest[usize::from(faces)] += 1;
            let found = a.faced(&b, false, reach);
            let here = match pinch {
                Pinch::Here(x) => Some(x),
                _ => None,
            };
            for f in found.into_iter().chain(here) {
                let d = f.points[1] - f.points[0];
                assert!(square(&d) >= NEARLY_GLANCING && f.wide < reach, "{n}");
                assert!(d.length() <= f.wide * (1.0 + 1e-12), "{n}");
            }
            counts[0] += usize::from(clear);
            counts[1] += usize::from(slot);
            counts[2] += usize::from(found.is_some());
        }
        let all = counts.iter().chain(&nearest);
        assert!(all.clone().all(|c| *c > 50), "{counts:?} {nearest:?}");
    }
}
