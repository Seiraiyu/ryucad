//! Thin regions of a body (ryucad 36, design 1230, #1293): pairs of its
//! faces that don't touch yet lie closer than a threshold. That is a
//! wall, a gap or a narrow step a few microns across, which no view
//! shows and which is almost always a mistake (a sketch a hair inside a
//! face).
//!
//! Faces that share a vertex are never compared: their distance is zero
//! where they meet, so a knife edge between two faces meeting at a tiny
//! angle isn't found. Faces that cross away from their edges are the
//! self-intersection check's ([`crate::check::check_intersections`]), so
//! a distance of exactly zero isn't reported here.
//!
//! A wall or a gap is also near the faces around it: a bore stopped 3 µm
//! under a plate's top leaves its cap 3 µm under the top (a wall), and
//! its side's rim 3 µm under it too. A narrow pair is the same region
//! seen again when one of its faces touches a face that makes a wall or a
//! gap with the other, and is left out. A step or a face narrower than
//! the threshold, with no wall or gap beside it, stays.
//!
//! A box tree over the faces' boxes, each grown by the threshold, gives
//! the candidate pairs. One certified mesh of the whole body, a
//! thousandth of its size, clears most of them: a pair with no two
//! triangles within the threshold, both chords and each triangle's own
//! tolerance is clear without measuring it. A triangle's tolerance is its
//! corners': an edge's at the edge's samples, a vertex's at a vertex,
//! none inside the face, so a healed face's one wide edge widens only the
//! triangles beside it (#1498).
//!
//! The pairs left are measured in rounds, a mesh round each
//! ([`super::distance`]'s, with each triangle's own tolerance). The first
//! takes the pre-filter's mesh; each later one meshes each face of its
//! pairs once, alone ([`crate::mesh`]'s `tessellate_faces_in`), at the
//! round's chord, and every pair that face is in shares it, so the pass
//! costs about linearly in its pairs (#1498: it meshed the whole body for
//! each pair every round). After a round a pair waits for the coarsest
//! chord on the ladder `t / 32 × 4^k` that could settle it: under half
//! its gap past the threshold, which could clear it, else the ladder's
//! foot. Faces that may meet are tested only there. A pair whose face
//! doesn't mesh at a chord is judged by its last round's bound. A pair
//! whose bound still straddles the threshold at the foot is unchecked.
//! Pairs and faces run on the current rayon pool and are gathered in
//! order: one thread and many give the same bits.

use super::distance::{Distance, Prep, Round, Side, Step, closed_form, position_slack};
use super::{Entity, Value};
use crate::Error;
use crate::geom::{Point3, Rigid, Vector3};
use crate::intersect::broad::BoxTree;
use crate::intersect::face_box;
use crate::mesh::{BodyMesh, MeshParams, tessellate_faces_in, tessellate_in};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, FaceId, Sense, VertexId};
use crate::work::{Meter, Work};
use std::collections::BTreeSet;

/// How [`thin`] looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThinOptions {
    /// Faces closer than this, in metres, are thin. Zero (or anything not
    /// a positive finite number) finds nothing.
    pub threshold: f64,
}

/// What lies between two faces found close.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThinKind {
    /// Material: the faces face away from each other (a skin).
    Wall,
    /// Empty space: they face each other (a slit).
    Gap,
    /// Neither: a step a few microns high, or a face narrower than the
    /// threshold between them.
    Narrow,
}

/// Two faces of a body closer than the threshold, the nearest points of
/// each, and what lies between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thin {
    pub faces: [FaceId; 2],
    pub distance: Value,
    pub points: [Point3; 2],
    pub kind: ThinKind,
}

/// What [`thin`] found: the thin pairs, the pairs measured and left
/// undecided, and the pairs a capped pass left unmeasured, each in pair
/// order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThinReport {
    pub thin: Vec<Thin>,
    /// Pairs measured and left undecided: a measure refusal, or a bound
    /// that straddles the threshold (#1494).
    pub unchecked: Vec<[FaceId; 2]>,
    /// Pairs the cap left unmeasured (#1498), empty unless `capped`.
    pub skipped: Vec<[FaceId; 2]>,
    /// The pass spent its cap ([`THIN_CAP`], #1496).
    pub capped: bool,
}

/// The work one body's thin pass may take (#1496, release 12.B): once
/// its pairs have spent it, the pairs left are skipped. The owner's
/// exception to the 16-times rule of `docs/claude/kernel-work.md`: census
/// XIX (cox-worker-2, 2026-12-10) found the largest pass of the committed
/// corpus and the pinned STEP corpora at 26,361,355 units (the
/// radial-engine project's propeller hub, 482 faces), so `1 << 25` is a
/// margin of 1.27 times (GAP's 3.88, question 1662, is the precedent).
/// The rule's `1 << 29` would let the Voron Switchwire's check take about
/// 1.6 times v0.11.1's; a warning check's time is bounded instead.
pub const THIN_CAP: u64 = 1 << 25;

/// Pairs measured between looks at the cap: a cap is passed by at most
/// one chunk's work, and a chunk is the same on any thread count.
const CHUNK: usize = 64;

/// The pairs of `body`'s faces that share no vertex and lie closer than
/// `opts.threshold`. See the module documentation.
pub fn thin(body: &Body, opts: &ThinOptions) -> Result<ThinReport, Error> {
    thin_with(body, opts, &Work::unlimited())
}

/// [`thin`] under `work`: `Cancelled` or `BudgetExceeded` when it stops.
pub fn thin_with(body: &Body, opts: &ThinOptions, work: &Work) -> Result<ThinReport, Error> {
    thin_with_cap(body, opts, work, THIN_CAP, CHUNK)
}

/// [`thin_with`] with its pairs measured `chunk` at a time and stopped
/// once they have spent `cap`: the tests' small caps and chunks.
#[doc(hidden)]
pub fn thin_with_cap(
    body: &Body,
    opts: &ThinOptions,
    work: &Work,
    cap: u64,
    chunk: usize,
) -> Result<ThinReport, Error> {
    crate::work::run(work, |m| thin_in(body, opts, cap, chunk.max(1), m))
}

/// One pair's verdict.
#[derive(Clone, Copy)]
enum Pair {
    Clear,
    Thin(Thin),
    Unchecked([FaceId; 2]),
}

fn thin_in(
    body: &Body,
    opts: &ThinOptions,
    cap: u64,
    chunk: usize,
    m: &Meter<'_>,
) -> Result<ThinReport, Error> {
    let start = m.spent();
    let t = opts.threshold;
    if !(t.is_finite() && t > 0.0) {
        return Ok(ThinReport::default());
    }
    let faces: Vec<FaceId> = body.faces().collect();
    let corners: Vec<BTreeSet<VertexId>> = faces.iter().map(|&f| vertices(body, f)).collect();
    let boxes: Vec<_> = faces
        .iter()
        .enumerate()
        .map(|(i, &f)| (face_box(body, f).grow(t), i))
        .collect();
    let pairs: Vec<(usize, usize)> = BoxTree::new(boxes)
        .self_pairs()
        .into_iter()
        .filter(|&(i, j)| corners[i].is_disjoint(&corners[j]))
        .collect();
    let mut near = Near::of(body, &faces, &pairs, m);
    let spent = || m.spent().saturating_sub(start);
    // Each pair's verdict, `None` while it is measured, and still `None`
    // for the pairs the cap left (#1496). The pre-filter's mesh counts
    // towards the cap.
    let mut verdict: Vec<Option<Pair>> = vec![None; pairs.len()];
    let mut capped = false;
    // The pre-filter and the closed forms, a chunk at a time.
    let all: Vec<usize> = (0..pairs.len()).collect();
    let mut open: Vec<usize> = Vec::new();
    for ks in all.chunks(chunk) {
        if spent() >= cap {
            capped = true;
            break;
        }
        let got = m.par_map(ks, |_, &k| {
            let (i, j) = pairs[k];
            if near.clear(i, j, t) {
                return Ok(Some(Pair::Clear));
            }
            closed(body, [faces[i], faces[j]], t)
        });
        for (&k, v) in ks.iter().zip(got) {
            match v? {
                Some(p) => verdict[k] = Some(p),
                None => open.push(k),
            }
        }
    }
    // Mesh rounds: each face of the round's pairs meshed once, at the
    // round's chord, and shared by every pair it is in (#1498). The first
    // round's chord is the pre-filter's, whose mesh it takes. After it a
    // pair waits for the coarsest chord on the ladder `t / 32 × 4^k` that
    // could settle it: under half its gap past the threshold, which could
    // clear it, else the ladder's foot, where its bound is as close as the
    // rounds get. Each round takes the pairs waiting for the coarsest
    // chord any of them waits for.
    let target = t / 4.0;
    let floor = (t / 32.0).max(10.0 * LINEAR_RESOLUTION);
    let mut wait: Vec<(usize, f64)> = open.iter().map(|&k| (k, near.chord)).collect();
    let mut first = true;
    let mut last: Vec<Option<Distance>> = vec![None; pairs.len()];
    while !wait.is_empty() && !capped {
        let chord = wait.iter().map(|w| w.1).fold(0.0f64, f64::max);
        let open: Vec<usize> = wait.iter().filter(|w| w.1 == chord).map(|w| w.0).collect();
        wait.retain(|w| w.1 != chord);
        let mut need: Vec<usize> = open
            .iter()
            .flat_map(|&k| [pairs[k].0, pairs[k].1])
            .collect();
        need.sort_unstable();
        need.dedup();
        let mut preps: Vec<Option<Prep>> = (0..faces.len()).map(|_| None).collect();
        if first && near.mesh.is_some() {
            for &i in &need {
                preps[i] = near.preps[i].take();
            }
        } else {
            let params = MeshParams {
                max_triangles: FACE_TRIANGLES,
                ..MeshParams::new(chord, 0.5)
            };
            for is in need.chunks(chunk) {
                if spent() >= cap {
                    capped = true;
                    break;
                }
                let got = m.par_map(is, |m, &i| {
                    // A face that doesn't mesh at this chord has no
                    // `Prep`: its pairs are judged by their last round's
                    // bound, and are unchecked only where there is none.
                    let mesh = tessellate_faces_in(body, &[faces[i]], &params, m);
                    let mesh = mesh.ok()?;
                    if !mesh.faults.is_empty() {
                        return None;
                    }
                    let at = position_slack(body, &mesh);
                    Some(Prep::of(&side(body, faces[i]), Some(&mesh), Some(&at)))
                });
                for (&i, p) in is.iter().zip(got) {
                    preps[i] = p;
                }
            }
            if m.halted() {
                return Err(Error::Cancelled);
            }
            if capped {
                break;
            }
        }
        first = false;
        // Each pair's round, a chunk at a time.
        for ks in open.chunks(chunk) {
            if spent() >= cap {
                capped = true;
                break;
            }
            let got = m.par_map(ks, |m, &k| {
                let (i, j) = pairs[k];
                let (Some(pa), Some(pb)) = (&preps[i], &preps[j]) else {
                    // A face that doesn't mesh at this chord: the pair is
                    // judged by its last round's bound, or unchecked.
                    return Ok(Err(match last[k] {
                        Some(d) => judge(body, [faces[i], faces[j]], d, t),
                        None => Pair::Unchecked([faces[i], faces[j]]),
                    }));
                };
                let (a, b) = (side(body, faces[i]), side(body, faces[j]));
                let both = face_box(body, faces[i]).union(&face_box(body, faces[j]));
                let round = Round {
                    chord,
                    size: (both.max() - both.min()).length().max(LINEAR_RESOLUTION),
                    target,
                    clear_of: Some(t),
                    meets: chord <= floor,
                };
                match round.step(&a, &b, pa, pb, m) {
                    Ok(Step::Done(d)) => Ok(Err(judge(body, [faces[i], faces[j]], d, t))),
                    Ok(Step::Again(d)) => Ok(Ok(d)),
                    Err(Error::InvalidMeasure(_)) => Ok(Err(Pair::Unchecked([faces[i], faces[j]]))),
                    Err(e) => Err(e),
                }
            });
            for (&k, v) in ks.iter().zip(got) {
                match v? {
                    Err(p) => verdict[k] = Some(p),
                    Ok(d) => {
                        last[k] = Some(d);
                        match rung(floor, chord, (d.distance.value() - t) / 2.0) {
                            Some(c) => wait.push((k, c)),
                            // Its bound is as close as the rounds get:
                            // judged as it is.
                            None => {
                                let (i, j) = pairs[k];
                                verdict[k] = Some(judge(body, [faces[i], faces[j]], d, t));
                            }
                        }
                    }
                }
            }
        }
    }
    let mut out = ThinReport {
        capped,
        ..ThinReport::default()
    };
    for (k, v) in verdict.into_iter().enumerate() {
        match v {
            Some(Pair::Clear) => {}
            Some(Pair::Thin(x)) => out.thin.push(x),
            Some(Pair::Unchecked(f)) => out.unchecked.push(f),
            None => out.skipped.push([faces[pairs[k].0], faces[pairs[k].1]]),
        }
    }
    // A narrow pair beside a wall or a gap is that region again.
    let index = |f: FaceId| faces.iter().position(|&g| g == f).expect("a face");
    let opposed: Vec<[usize; 2]> = out
        .thin
        .iter()
        .filter(|t| t.kind != ThinKind::Narrow)
        .map(|t| [index(t.faces[0]), index(t.faces[1])])
        .collect();
    let touches = |i: usize, j: usize| i == j || !corners[i].is_disjoint(&corners[j]);
    let echoed = |a: usize, b: usize| {
        opposed.iter().any(|&[x, y]| {
            (x == a && touches(y, b))
                || (y == a && touches(x, b))
                || (x == b && touches(y, a))
                || (y == b && touches(x, a))
        })
    };
    out.thin
        .retain(|t| t.kind != ThinKind::Narrow || !echoed(index(t.faces[0]), index(t.faces[1])));
    Ok(out)
}

/// The chord on the ladder `floor × 4^k` a pair waits for after a round
/// at `chord`: the coarsest no wider than `want` (half its gap past the
/// threshold), the ladder's foot where none is, and `None` once the round
/// was at the foot.
fn rung(floor: f64, chord: f64, want: f64) -> Option<f64> {
    if chord <= floor {
        return None;
    }
    let mut c = floor;
    while c * 4.0 <= want && c * 4.0 < chord {
        c *= 4.0;
    }
    Some(c)
}

/// The most triangles the pre-filter's mesh of the body may have.
const MAX_TRIANGLES: u64 = 4_000_000;

/// The most triangles one face's mesh may have in a later round: a face
/// past it at that round's chord leaves its pairs unchecked (#1498).
const FACE_TRIANGLES: u64 = 1 << 18;

/// Face `f` of `body` as a side of a measure, unplaced.
fn side(body: &Body, f: FaceId) -> Side<'_> {
    Side::new((body, Entity::Face(f), &Rigid::IDENTITY)).expect("a live face")
}

/// A pair's closed form, judged, or `None` where it has none.
fn closed(body: &Body, faces: [FaceId; 2], t: f64) -> Result<Option<Pair>, Error> {
    let (a, b) = (side(body, faces[0]), side(body, faces[1]));
    Ok(closed_form(&a, &b).map(|d| judge(body, faces, d, t)))
}

/// The pre-filter: one certified mesh of the body, a thousandth of its
/// size, and each face's pieces of it with each triangle's own tolerance
/// ([`Prep`]), which the first mesh round takes. Empty where the body
/// doesn't mesh, so every pair is measured.
struct Near {
    mesh: Option<BodyMesh>,
    preps: Vec<Option<Prep>>,
    chord: f64,
    size: f64,
}

impl Near {
    fn of(body: &Body, faces: &[FaceId], pairs: &[(usize, usize)], m: &Meter<'_>) -> Near {
        let size = faces
            .iter()
            .map(|&f| face_box(body, f))
            .reduce(|a, b| a.union(&b))
            .map_or(LINEAR_RESOLUTION, |b| (b.max() - b.min()).length())
            .max(LINEAR_RESOLUTION);
        let chord = (size * 1e-3).max(10.0 * LINEAR_RESOLUTION);
        let none = Near {
            mesh: None,
            preps: Vec::new(),
            chord,
            size,
        };
        if pairs.is_empty() {
            return none;
        }
        let params = MeshParams {
            max_triangles: MAX_TRIANGLES,
            ..MeshParams::new(chord, 0.5)
        };
        let Ok(mesh) = tessellate_in(body, &params, m) else {
            return none;
        };
        let at = position_slack(body, &mesh);
        let preps = m.par_map(faces, |_, &f| {
            if mesh.faults.iter().any(|x| x.face == f)
                || !mesh
                    .faces
                    .iter()
                    .any(|fm| fm.face == f && !fm.triangles.is_empty())
            {
                return None;
            }
            Some(Prep::of(&side(body, f), Some(&mesh), Some(&at)))
        });
        Near {
            mesh: Some(mesh),
            preps,
            chord,
            size,
        }
    }

    /// Whether faces `i` and `j` are surely `t` or more apart by their
    /// meshes.
    fn clear(&self, i: usize, j: usize, t: f64) -> bool {
        let (Some(Some(a)), Some(Some(b))) = (self.preps.get(i), self.preps.get(j)) else {
            return false;
        };
        // No two triangles within the threshold plus both chords, both
        // triangles' own tolerances and rounding: the faces are at least
        // the threshold apart (#1498: a triangle's tolerance is its
        // corners', not its face's widest edge's).
        let reach = t + 2.0 * self.chord + 1e-12 * self.size;
        !a.any_within(b, reach)
    }
}

/// The vertices of face `f`: its edges' ends and any lone vertex.
fn vertices(body: &Body, f: FaceId) -> BTreeSet<VertexId> {
    let mut out = BTreeSet::new();
    for l in body.face_loops(f) {
        if let Some(v) = body.loops[l].vertex {
            out.insert(v);
        }
        for fin in body.loop_fins(l) {
            let e = &body.edges[body.fins[fin].edge];
            out.insert(e.start);
            out.insert(e.end);
        }
    }
    out
}

/// Faces `faces` judged against threshold `t` by their measure `d`:
/// clear, thin, or undecided.
fn judge(body: &Body, faces: [FaceId; 2], d: Distance, t: f64) -> Pair {
    let (v, lower) = (d.distance.value(), d.distance.value() - d.distance.bound());
    // Faces that meet are the self-intersection check's; faces surely the
    // threshold or more apart are clear.
    if v <= 0.0 || lower >= t {
        return Pair::Clear;
    }
    // Measured at or past the threshold but not surely clear of it (the
    // faces' tolerances wider than their gap hold the lower bound down,
    // #1494): undecided, never a thin pair named at a distance past `t`.
    if v >= t {
        return Pair::Unchecked(faces);
    }
    Pair::Thin(Thin {
        faces,
        distance: d.distance,
        points: d.points,
        kind: kind(body, faces, d.points),
    })
}

/// What lies between `faces` near `points`, by their outward normals
/// there: opposed normals facing away from each other are a wall,
/// towards each other a gap; anything else a narrow step.
fn kind(body: &Body, faces: [FaceId; 2], points: [Point3; 2]) -> ThinKind {
    let (Some(na), Some(nb)) = (
        outward(body, faces[0], points[0]),
        outward(body, faces[1], points[1]),
    ) else {
        return ThinKind::Narrow;
    };
    if na.dot(nb) > -0.5 {
        return ThinKind::Narrow;
    }
    let d = points[1] - points[0];
    match (na.dot(d), nb.dot(d)) {
        (a, b) if a < 0.0 && b > 0.0 => ThinKind::Wall,
        (a, b) if a > 0.0 && b < 0.0 => ThinKind::Gap,
        _ => ThinKind::Narrow,
    }
}

/// Face `f`'s outward unit normal at its point nearest `p`.
fn outward(body: &Body, f: FaceId, p: Point3) -> Option<Vector3> {
    let face = &body.faces[f];
    let s = &body.surfaces[face.surface];
    let (u, v) = s.project(p).param;
    let n = s.normal(u, v)?.get();
    Some(match face.sense {
        Sense::Forward => n,
        Sense::Reversed => -n,
    })
}
