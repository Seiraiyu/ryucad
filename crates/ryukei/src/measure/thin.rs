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
//! thousandth of its size, clears most of them: a pair whose meshes lie
//! further apart than both chords, both faces' tolerances and the
//! threshold is clear without measuring it (a gear's flanks, whose boxes
//! overlap, were measured one pair at a time, each meshing the whole
//! gear). Each pair left's distance ([`super::distance`]) stops
//! once its lower bound clears the threshold, so pairs millimetres apart
//! cost one coarse round, and is refined to a quarter of the threshold
//! otherwise. A pair whose bound still straddles the threshold is
//! reported with that bound. Pairs run on the current rayon pool and are
//! gathered in pair order: one thread and many give the same bits.

use super::distance::{DistanceOptions, distance_in};
use super::meshes::MeshTree;
use super::{Entity, Value};
use crate::Error;
use crate::geom::{Point3, Rigid, Vector3};
use crate::intersect::broad::BoxTree;
use crate::intersect::face_box;
use crate::mesh::{MeshParams, tessellate_in};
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
    let near = Near::of(body, &faces, &pairs, m);
    // The pairs a chunk at a time; past the cap the rest are unchecked
    // (#1496). The pre-filter's mesh counts towards it.
    let mut found = Vec::with_capacity(pairs.len());
    let mut capped = false;
    let mut skipped: Vec<[FaceId; 2]> = Vec::new();
    for chunk in pairs.chunks(chunk) {
        if m.spent().saturating_sub(start) >= cap {
            capped = true;
            skipped.extend(chunk.iter().map(|&(i, j)| [faces[i], faces[j]]));
            continue;
        }
        found.extend(m.par_map(chunk, |m, &(i, j)| {
            if near.clear(i, j, t) {
                return Ok(Pair::Clear);
            }
            pair(body, [faces[i], faces[j]], t, m)
        }));
    }
    let mut out = ThinReport {
        capped,
        skipped,
        ..ThinReport::default()
    };
    for p in found {
        match p? {
            Pair::Clear => {}
            Pair::Thin(x) => out.thin.push(x),
            Pair::Unchecked(f) => out.unchecked.push(f),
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

/// The pre-filter: each face's triangles in one certified mesh of the
/// body, its chord, and each face's tolerance. Empty where the body
/// doesn't mesh, so every pair is measured.
struct Near {
    trees: Vec<Option<MeshTree>>,
    chord: f64,
    slack: Vec<f64>,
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
            trees: Vec::new(),
            chord,
            slack: Vec::new(),
            size,
        };
        if pairs.is_empty() {
            return none;
        }
        let params = MeshParams {
            max_triangles: 4_000_000,
            ..MeshParams::new(chord, 0.5)
        };
        let Ok(mesh) = tessellate_in(body, &params, m) else {
            return none;
        };
        let trees = faces
            .iter()
            .map(|&f| {
                if mesh.faults.iter().any(|x| x.face == f) {
                    return None;
                }
                let fm = mesh.faces.iter().find(|fm| fm.face == f)?;
                let triangles: Vec<[Point3; 3]> = mesh.triangles
                    [fm.triangles.start as usize..fm.triangles.end as usize]
                    .iter()
                    .map(|t| t.map(|k| mesh.positions[mesh.corners[k as usize].position as usize]))
                    .collect();
                (!triangles.is_empty()).then(|| MeshTree::new(triangles))
            })
            .collect();
        let slack = faces.iter().map(|&f| tolerance(body, f)).collect();
        Near {
            trees,
            chord,
            slack,
            size,
        }
    }

    /// Whether faces `i` and `j` are surely `t` or more apart by their
    /// meshes.
    fn clear(&self, i: usize, j: usize, t: f64) -> bool {
        let (Some(Some(a)), Some(Some(b))) = (self.trees.get(i), self.trees.get(j)) else {
            return false;
        };
        // No two triangles within the threshold plus both chords, both
        // tolerances and rounding: the faces are at least the threshold
        // apart. `any_within` prunes by that distance, where `nearest`
        // would search for the nearest pair.
        let reach = t + 2.0 * self.chord + self.slack[i] + self.slack[j] + 1e-12 * self.size;
        !a.any_within(b, reach)
    }
}

/// The largest tolerance of face `f`'s edges and vertices.
fn tolerance(body: &Body, f: FaceId) -> f64 {
    let mut t = LINEAR_RESOLUTION;
    for l in body.face_loops(f) {
        for fin in body.loop_fins(l) {
            let e = &body.edges[body.fins[fin].edge];
            t = t
                .max(e.tolerance.get())
                .max(body.vertices[e.start].tolerance.get())
                .max(body.vertices[e.end].tolerance.get());
        }
    }
    t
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

/// Faces `faces` measured against threshold `t`: clear, thin, or not
/// measurable.
fn pair(body: &Body, faces: [FaceId; 2], t: f64, m: &Meter<'_>) -> Result<Pair, Error> {
    let both = face_box(body, faces[0]).union(&face_box(body, faces[1]));
    let size = (both.max() - both.min()).length().max(LINEAR_RESOLUTION);
    let opts = DistanceOptions {
        tolerance: t / 4.0 / size,
        closed_only: false,
    };
    let id = Rigid::IDENTITY;
    let d = match distance_in(
        (body, Entity::Face(faces[0]), &id),
        (body, Entity::Face(faces[1]), &id),
        &opts,
        Some(t),
        m,
    ) {
        Ok(d) => d,
        Err(Error::InvalidMeasure(_)) => return Ok(Pair::Unchecked(faces)),
        Err(e) => return Err(e),
    };
    let (v, lower) = (d.distance.value(), d.distance.value() - d.distance.bound());
    // Faces that meet are the self-intersection check's; faces surely the
    // threshold or more apart are clear.
    if v <= 0.0 || lower >= t {
        return Ok(Pair::Clear);
    }
    // Measured at or past the threshold but not surely clear of it (the
    // faces' tolerances wider than their gap hold the lower bound down,
    // #1494): undecided, never a thin pair named at a distance past `t`.
    if v >= t {
        return Ok(Pair::Unchecked(faces));
    }
    Ok(Pair::Thin(Thin {
        faces,
        distance: d.distance,
        points: d.points,
        kind: kind(body, faces, d.points),
    }))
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
