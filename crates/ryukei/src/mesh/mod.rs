//! Tessellation: a body's faces as triangles certified to lie within a
//! chord tolerance of the exact geometry.
//!
//! [`tessellate`] works in stages. Each edge is sampled once, finely
//! enough for its curve and for every face it bounds; its samples are
//! shared by those faces, so the mesh is watertight by index. Each face is
//! then triangulated in its parameter plane from its edges' samples and
//! refined until every triangle passes the certified chord and angle
//! tests. A face that needs a boundary segment split asks its edge for a
//! sample there, and the faces on that edge are meshed again (at most
//! three rounds). Last, the pieces are assembled in ID order.
//!
//! A face that can't be meshed within the guarantees is left out and
//! reported as a [`FaceFault`]; every other face is still meshed. A face
//! narrower than the chord whose loops make no region, after one round of
//! its requests, is drawn as a strip between its sides instead ([`strip`]).
//!
//! Edges, and then faces, are meshed in parallel on the current rayon
//! pool (a caller picks the threads with `ThreadPool::install`). Each is a
//! pure function of the body, the parameters and the edges' samples, and
//! the results are collected in ID order, so the mesh is the same bits on
//! one thread or many.

mod assemble;
mod bound;
mod cdt;
mod check;
mod domain;
mod edge;
mod params;
mod refine;
mod strip;
pub(crate) mod uv;

pub use check::{MeshCheckFault, check_mesh};
pub use params::MeshParams;

pub(crate) use bound::triangle_turn;

use crate::Error;
use crate::geom::{Curve, Point2, Point3, Surface, UnitVector3};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, EdgeId, FaceId, VertexId};
use crate::work::{Meter, Work};
use bound::Targets;
use core::ops::Range;
use domain::{Anchor, BadDomain, Domain, Loops, gather, gather_at_corners};
use edge::{EdgeSamples, discretize_in};
use refine::{Chord, Stop, refine_in};
use std::collections::BTreeMap;
use uv::FaceGeom;

/// A body's mesh.
///
/// `positions` holds every point once: first the body's live vertices in
/// `VertexId` order, then each edge's inner samples in `EdgeId` order,
/// then the points inside faces. A point shared by several faces (a vertex,
/// an edge sample, a seam point) is one position, so the mesh is
/// watertight by index. What differs per face, its parameters and its
/// normal, is in `corners`.
#[derive(Clone, Debug, PartialEq)]
pub struct BodyMesh {
    pub positions: Vec<Point3>,
    pub corners: Vec<Corner>,
    /// Indices into `corners`, counterclockwise seen from outside the
    /// solid.
    pub triangles: Vec<[u32; 3]>,
    /// The meshed faces in `FaceId` order: faulted faces are left out.
    pub faces: Vec<FaceMesh>,
    /// Every live edge in `EdgeId` order.
    pub edges: Vec<EdgePolyline>,
    /// Empty when every guarantee holds.
    pub faults: Vec<FaceFault>,
}

/// One face's use of a position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub position: u32,
    /// The surface parameters, unwrapped into one period: the two sides of
    /// a seam have different parameters at one position.
    pub uv: Point2,
    /// The face's outward unit normal. At a pole or an apex it is the
    /// surface's limit normal from this corner's side.
    pub normal: UnitVector3,
}

/// One face's corners and triangles.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceMesh {
    pub face: FaceId,
    pub corners: Range<u32>,
    pub triangles: Range<u32>,
    /// Drawn as a strip between its sides ([`strip`]), not from a domain:
    /// [`check_mesh`] excuses this face's inverted slivers, and no other's.
    pub strip: bool,
}

/// The positions along an edge, from its start vertex to its end, and
/// their curve parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgePolyline {
    pub edge: EdgeId,
    pub positions: Vec<u32>,
    pub params: Vec<f64>,
}

/// A face left out of the mesh, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceFault {
    pub face: FaceId,
    pub kind: MeshFaultKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshFaultKind {
    /// An edge's samples lie farther from the face's surface than the
    /// edge's tolerance.
    EdgeOffSurface { edge: EdgeId },
    /// The face's loops don't make a region of its parameter plane.
    BadDomain,
    /// A triangle (or edge segment) fails its tests even at the smallest
    /// size refinement goes to.
    RefinementStalled,
    /// The face still needed a sample on this edge after the last round.
    BoundaryNotResolved { edge: EdgeId },
}

impl BodyMesh {
    /// The triangles as indices into `positions`: welded, for export and
    /// clash detection.
    pub fn welded_triangles(&self) -> impl Iterator<Item = [u32; 3]> + '_ {
        self.triangles
            .iter()
            .map(|t| t.map(|c| self.corners[c as usize].position))
    }
}

/// The round from which a face narrower than the chord whose loops make
/// no region is drawn as a strip ([`strip`]): after one round of its
/// boundary requests, so a face they settle meshes as before (a tolerant
/// face of the `tolerant_booleans` golden section does), and a coil's
/// big face beside two wire-end slivers is meshed twice, not twelve times
/// (#598).
const STRIP_AFTER: usize = 1;

/// The round after which an edge still asked for samples is halved all
/// along rather than split where asked.
const HALVE_AFTER: usize = 3;

/// Rounds in which an edge still asked for samples keeps the ones it has
/// and is split only where asked ([`quartered`]), before the halving all
/// along of [`HALVE_AFTER`] starts from where they did (#1843). Bodies
/// whose walls are about as tall as the chord settle in two to seven;
/// halved all along, they made over 50 times the triangles.
const LOCAL_ROUNDS: usize = 10;

/// [`LOCAL_ROUNDS`] for [`tessellate_faces_in`], which allows fewer rounds
/// of halving too.
const FACE_LOCAL_ROUNDS: usize = 3;

/// Rounds of boundary split requests before a face gives up. Most faces
/// need none or one; a thin tube's band (a slot turned whole) asks for its
/// boundary circles several times finer than the edge pass gives, and each
/// round only halves the segments it asks about, so it takes about ten.
const ROUNDS: usize = 12;

/// Rounds more for a face given its second try after the last round.
const SECOND_TRY_ROUNDS: usize = 4;

/// One face's state between rounds.
struct FaceWork {
    domain: Option<Domain>,
    /// A face narrower than the chord drawn as a strip ([`strip`]).
    strip: Option<strip::Strip>,
    fault: Option<MeshFaultKind>,
    /// Whether the fault is an edge whose samples stalled.
    stalled_edge: bool,
    requests: Vec<(EdgeId, f64)>,
    /// Edges asked for samples matched across a cusp (see
    /// `domain::cusp_requests`): never halved all along, which would
    /// unmatch them.
    cusp: Vec<EdgeId>,
    too_large: bool,
    triangles: u64,
    /// Refinement's certified turn for each triangle of the domain (see
    /// `Refined::turns`).
    turns: Vec<f64>,
}

/// The round loop as it stood when its local rounds began
/// ([`LOCAL_ROUNDS`]), to go on from as if they had never run. Samples,
/// faces' work and geometry are kept only where a local round replaced
/// them.
struct Saved<'a> {
    round: usize,
    last: usize,
    todo: Vec<FaceId>,
    requests: Vec<(EdgeId, f64)>,
    moved: Vec<EdgeId>,
    extras: Vec<Vec<f64>>,
    split: Vec<Chord>,
    reseamed: Vec<bool>,
    samples: BTreeMap<usize, Option<EdgeSamples>>,
    work: BTreeMap<usize, Option<FaceWork>>,
    geoms: BTreeMap<usize, Option<FaceGeom<'a>>>,
}

/// An edge's samples `params` with every segment one of `asked` lies in
/// cut in four. The samples stay, so a segment that passed is never made
/// longer again: sampling the edge afresh from the requests alone drops
/// the samples its own bisection made, and faces ask for them anew.
fn quartered(params: &[f64], asked: impl Iterator<Item = f64>) -> Vec<f64> {
    let mut out = params.to_vec();
    for t in asked {
        let i = params.partition_point(|&x| x <= t);
        if i == 0 || i == params.len() {
            continue;
        }
        let (a, b) = (params[i - 1], params[i]);
        out.extend([0.25, 0.5, 0.75].map(|k| a + (b - a) * k));
    }
    out
}

/// Meshes a body. See the module documentation.
///
/// Fails with `InvalidMeshParams`, or `MeshTooLarge` when the mesh would
/// pass `params.max_triangles`.
pub fn tessellate(body: &Body, params: &MeshParams) -> Result<BodyMesh, Error> {
    tessellate_with(body, params, &Work::unlimited())
}

/// [`tessellate`] under `work`: `Cancelled` or `BudgetExceeded` when it
/// stops.
pub fn tessellate_with(body: &Body, params: &MeshParams, work: &Work) -> Result<BodyMesh, Error> {
    crate::work::run(work, |m| tessellate_in(body, params, m))
}

/// [`tessellate`] charging `m`, for healing and measures.
pub(crate) fn tessellate_in(
    body: &Body,
    params: &MeshParams,
    m: &Meter,
) -> Result<BodyMesh, Error> {
    tessellate_turns_in(body, params, m).map(|(mesh, _)| mesh)
}

/// [`tessellate_in`], with each triangle's certified normal turn in the
/// mesh's triangle order: the turn the angle test passed it at, which is
/// [`triangle_turn`]'s for its corners' parameters, bit for bit (NaN for a
/// triangle refinement never passed, which a sound mesh doesn't have).
/// Mass's area bound reads it rather than bounding every triangle again
/// (#308).
pub(crate) fn tessellate_turns_in(
    body: &Body,
    params: &MeshParams,
    m: &Meter,
) -> Result<(BodyMesh, Vec<f64>), Error> {
    tessellate_on(body, params, None, [ROUNDS, LOCAL_ROUNDS], true, m)
}

/// [`tessellate_in`] of `faces` alone (sorted, no repeats), for a measure
/// that needs a few faces' meshes at a chord finer than the body's
/// (`measure::thin`, #1498). Their edges are sampled from the geometry
/// of every face they bound, as the whole body's mesh first samples them,
/// and only `faces` ask for more samples or are meshed. The mesh holds
/// those faces, their edges, and every vertex of the body (positions keep
/// their layout); `faults` names only those faces.
///
/// At most [`FACE_ROUNDS`] rounds of boundary requests, and no second try
/// for a face still asking after them: it is a `BoundaryNotResolved`
/// fault. Past the third, every edge still asked about is halved all
/// along each round, and the face's domain is built again from twice the
/// samples, charged by them ([`charge_domain`]).
pub(crate) fn tessellate_faces_in(
    body: &Body,
    faces: &[FaceId],
    params: &MeshParams,
    m: &Meter,
) -> Result<BodyMesh, Error> {
    tessellate_on(
        body,
        params,
        Some(faces),
        [FACE_ROUNDS, FACE_LOCAL_ROUNDS],
        true,
        m,
    )
    .map(|(mesh, _)| mesh)
}

/// Whether each of `faces` meshes on its own, in the order given, by
/// the rounds, second tries and limit the body's mesh gives it. For a
/// boolean that must not give a face no display can draw (#2311). Fails
/// with [`Error::MeshTooLarge`] by the first estimate alone, which says
/// nothing of whether the faces mesh: the boolean passes over them, and
/// the closer estimate would have it mesh them, slowly, and refuse what it
/// built before (#2459).
pub(crate) fn faces_mesh_in(
    body: &Body,
    faces: &[FaceId],
    params: &MeshParams,
    m: &Meter,
) -> Result<Vec<bool>, Error> {
    let (mesh, _) = tessellate_on(body, params, Some(faces), [ROUNDS, LOCAL_ROUNDS], false, m)?;
    Ok(faces
        .iter()
        .map(|&f| mesh.faults.iter().all(|x| x.face != f))
        .collect())
}

/// The rounds of boundary requests [`tessellate_faces_in`] allows: three
/// past the first halving all along. Three left 160 pairs of two
/// Switchwire bodies unchecked (faces still asking at a 0.3 mm chord),
/// six 20, at about the same cost (#1498).
const FACE_ROUNDS: usize = 6;

/// [`tessellate_turns_in`] of every face, or of `only`'s, in at most
/// `rounds` rounds of boundary requests, and `local` local ones
/// ([`LOCAL_ROUNDS`]) besides. A mesh too large by its estimate is
/// estimated again if `closer` ([`closer_estimate`]).
fn tessellate_on(
    body: &Body,
    params: &MeshParams,
    only: Option<&[FaceId]>,
    [rounds, local]: [usize; 2],
    closer: bool,
    m: &Meter,
) -> Result<(BodyMesh, Vec<f64>), Error> {
    let targets = params.targets()?;
    debug_assert!(crate::check::check_topology(body).is_empty());
    let faces: Vec<FaceId> = match only {
        Some(f) => f.to_vec(),
        None => body.faces().collect(),
    };
    // The edges to sample, and every face they bound: an edge's samples
    // follow the geometry of all its faces.
    let edges: Vec<EdgeId> = match only {
        Some(_) => {
            let mut e: Vec<EdgeId> = faces
                .iter()
                .flat_map(|&f| {
                    body.face_loops(f)
                        .flat_map(|l| body.loop_fins(l).map(|fin| body.fins[fin].edge))
                })
                .collect();
            e.sort();
            e.dedup();
            e
        }
        None => body.edges().collect(),
    };
    let geom_faces: Vec<FaceId> = match only {
        Some(_) => {
            let mut g: Vec<FaceId> = edges
                .iter()
                .flat_map(|&e| {
                    body.edge_fins(e)
                        .map(|fin| body.loops[body.fins[fin].loop_].face)
                })
                .chain(faces.iter().copied())
                .collect();
            g.sort();
            g.dedup();
            g
        }
        None => faces.clone(),
    };
    let mut geoms: Vec<Option<FaceGeom>> = vec![None; body.faces.slot_count()];
    for (f, g) in m.par_map(&geom_faces, |_, &f| (f, FaceGeom::new(body, f, &targets))) {
        geoms[f.index()] = Some(g);
    }
    let weld = coincident(body).map(std::sync::Arc::new);
    if let Some(w) = &weld {
        for g in geoms.iter_mut().flatten() {
            g.weld = Some(w.clone());
        }
    }
    let mut samples: Vec<Option<EdgeSamples>> = vec![None; body.edges.slot_count()];
    for (e, s) in m.par_map(&edges, |m, &e| {
        (e, discretize_in(body, e, &geoms, &targets, &[], m))
    }) {
        samples[e.index()] = Some(s);
    }
    let boxes = boxes(&faces, &geoms, &samples);
    let mut triangles = estimate(&boxes, params, m);
    if closer && triangles > params.max_triangles && !m.halted() {
        triangles = triangles.min(closer_estimate(&boxes, params, m));
    }
    if m.halted() {
        // `run` says which stop it was.
        return Err(Error::Cancelled);
    }
    if triangles > params.max_triangles {
        return Err(Error::MeshTooLarge { triangles });
    }
    let mut extras: Vec<Vec<f64>> = vec![Vec::new(); body.edges.slot_count()];
    let mut work: Vec<Option<FaceWork>> = (0..body.faces.slot_count()).map(|_| None).collect();
    // Chords between boundary points that faces split (see
    // `refine::chords`).
    let mut split: Vec<Chord> = Vec::new();
    let mut todo: Vec<FaceId> = faces.clone();
    let mut reseamed: Vec<bool> = vec![false; body.faces.slot_count()];
    // The last round: past `ROUNDS` only for faces given a second try
    // there (below).
    let mut last = rounds;
    let mut round = 0;
    // The state before the local rounds, while they run, and whether they
    // have begun: they run once.
    let mut saved: Option<Saved<'_>> = None;
    let mut tried = local == 0;
    // Faces given their second try early, on trial, each with the geometry
    // it had.
    let mut trial: Vec<(FaceId, Option<FaceGeom>)> = Vec::new();
    while round <= last {
        if m.halted() {
            return Err(Error::Cancelled);
        }
        let done: Vec<(FaceId, FaceWork)> = m.par_map(&todo, |m, &f| {
            let g = geoms[f.index()].as_ref().expect("live face");
            (
                f,
                mesh_face(
                    body,
                    g,
                    &samples,
                    &targets,
                    params.max_triangles,
                    &split,
                    round,
                    m,
                ),
            )
        });
        // A face whose loops graze its surface's seam is cut there into
        // slivers rounding can't settle: once, it takes its seam in a gap
        // its loops leave, and its edges are sampled again for it (issue
        // #449). Every face that meshes at its seam meshes as it did.
        let mut moved: Vec<EdgeId> = Vec::new();
        for (f, w) in done {
            if w.fault == Some(MeshFaultKind::BadDomain)
                && !reseamed[f.index()]
                && round < last
                && let Some(g) = geoms[f.index()].as_ref().and_then(|g| g.reseamed(body))
            {
                reseamed[f.index()] = true;
                let old = geoms[f.index()].replace(g);
                if let Some(s) = &mut saved {
                    s.geoms.entry(f.index()).or_insert(old);
                }
                moved.extend(
                    body.face_loops(f)
                        .flat_map(|l| body.loop_fins(l).map(|fin| body.fins[fin].edge)),
                );
            } else if w.fault.is_none()
                && !w.requests.is_empty()
                && round == ROUNDS
                && rounds == ROUNDS
                && saved.is_none()
                && !reseamed[f.index()]
                && let Some(g) = geoms[f.index()].as_ref().and_then(|g| g.reseamed(body))
            {
                // A face still asking for boundary samples after the last
                // round takes the same second try, with a few rounds more:
                // a tolerant vertex a hair off a sphere's pole, which its
                // edge runs into, drew requests ever nearer the pole and
                // never settled (plan 30.D). Every face that settles within
                // the rounds meshes as it did.
                reseamed[f.index()] = true;
                let old = geoms[f.index()].replace(g);
                if let Some(s) = &mut saved {
                    s.geoms.entry(f.index()).or_insert(old);
                }
                moved.extend(
                    body.face_loops(f)
                        .flat_map(|l| body.loop_fins(l).map(|fin| body.fins[fin].edge)),
                );
                last = ROUNDS + SECOND_TRY_ROUNDS;
            } else if w.stalled_edge
                && !reseamed[f.index()]
                && round < last
                && let Some(g) = geoms[f.index()].as_ref().and_then(|g| g.at_tips(body))
            {
                // An edge that runs to its depth limit beside a tip of the
                // face it ends within its tolerance of: once, it ends on
                // the tip (#2405). Every edge that is sampled whole is
                // sampled as it was.
                reseamed[f.index()] = true;
                let old = geoms[f.index()].replace(g);
                if let Some(s) = &mut saved {
                    s.geoms.entry(f.index()).or_insert(old);
                }
                moved.extend(face_edges(body, f));
            }
            let old = work[f.index()].replace(w);
            if let Some(s) = &mut saved {
                s.work.entry(f.index()).or_insert(old);
            }
        }
        moved.sort();
        moved.dedup();
        let mut requests: Vec<(EdgeId, f64)> = todo
            .iter()
            .flat_map(|f| work[f.index()].as_ref().expect("meshed").requests.clone())
            .collect();
        if requests.is_empty() && moved.is_empty() && round < last {
            // Chords between boundary points drawn by two faces.
            let shared = shared_chords(body, &faces, &work);
            if !shared.is_empty() {
                todo = shared
                    .iter()
                    .flat_map(|(_, faces)| faces.iter().copied())
                    .collect();
                todo.sort();
                todo.dedup();
                split.extend(shared.into_iter().map(|(c, _)| c));
                split.sort();
                split.dedup();
                round += 1;
                continue;
            }
        }
        let mut settled = requests.is_empty() && moved.is_empty();
        // What the local rounds still ask for inside a vertex's tolerance
        // is that vertex: no sample there ends the asking (#2397's corner
        // a fraction of a micron below its cone's tip, which two rulings
        // reach on opposite sides). The mesh stands as if nothing were asked.
        if !settled
            && saved.is_some()
            && round == last
            && moved.is_empty()
            && requests.iter().all(|&(e, t)| in_its_vertex(body, e, t))
        {
            settled = true;
            for f in &todo {
                work[f.index()].as_mut().expect("meshed").requests.clear();
            }
        }
        if (settled || round == last)
            && let Some(s) = saved.take()
        {
            // The local rounds are over. Their mesh stands only where every
            // face came out whole; anything else goes back to where they
            // began and is halved all along from there, as if they had
            // never run.
            let whole = |f: &FaceId| {
                work[f.index()]
                    .as_ref()
                    .is_some_and(|w| w.fault.is_none() && !w.too_large)
            };
            if settled
                && faces.iter().all(whole)
                && (round < last || shared_chords(body, &faces, &work).is_empty())
            {
                break;
            }
            // Still asking for samples along a ruling that stops short of
            // its cone's tip, a face would be halved to millions of
            // triangles: it takes its second try first (#2311).
            let asking: Vec<FaceId> = todo
                .iter()
                .copied()
                .filter(|f| {
                    local == LOCAL_ROUNDS
                        && trial.is_empty()
                        && !reseamed[f.index()]
                        && work[f.index()]
                            .as_ref()
                            .is_some_and(|w| w.fault.is_none() && !w.requests.is_empty())
                })
                .collect();
            for (k, x) in s.samples {
                samples[k] = x;
            }
            for (k, x) in s.work {
                work[k] = x;
            }
            for (k, x) in s.geoms {
                geoms[k] = x;
            }
            (round, last, todo) = (s.round, s.last, s.todo);
            (requests, moved) = (s.requests, s.moved);
            (extras, split, reseamed) = (s.extras, s.split, s.reseamed);
            // Where that didn't settle either, they go on as if it had not
            // been tried.
            let back = std::mem::take(&mut trial);
            for (f, g) in back {
                reseamed[f.index()] = false;
                geoms[f.index()] = g;
                moved.extend(face_edges(body, f));
            }
            for f in asking {
                let Some(g) = geoms[f.index()]
                    .as_ref()
                    .and_then(|g| g.reseamed_if_short(body))
                else {
                    continue;
                };
                reseamed[f.index()] = true;
                trial.push((f, geoms[f.index()].replace(g)));
                moved.extend(face_edges(body, f));
                // Its local rounds are begun again.
                tried = false;
            }
        } else if settled || round == last {
            break;
        }
        requests.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        requests.dedup();
        if round + 1 >= HALVE_AFTER && !tried {
            tried = true;
            saved = Some(Saved {
                round,
                last,
                todo: todo.clone(),
                requests: requests.clone(),
                moved: moved.clone(),
                extras: extras.clone(),
                split: split.clone(),
                reseamed: reseamed.clone(),
                samples: BTreeMap::new(),
                work: BTreeMap::new(),
                geoms: BTreeMap::new(),
            });
            last = round + local;
        }
        let mut redo: Vec<FaceId> = Vec::new();
        for &(e, t) in &requests {
            extras[e.index()].push(t);
        }
        // Remeshing a face moves its triangles, and now and then they ask
        // for boundary samples somewhere new every round. Past the first
        // few rounds, an edge still asked about keeps its samples and is
        // cut where asked, and where that doesn't settle, is halved all
        // along, so its samples close in geometrically and the asking
        // stops.
        if round + 1 >= HALVE_AFTER {
            let cusp: Vec<EdgeId> = todo
                .iter()
                .flat_map(|f| work[f.index()].as_ref().expect("meshed").cusp.clone())
                .collect();
            let mut asked: Vec<EdgeId> = requests.iter().map(|r| r.0).collect();
            asked.dedup();
            for e in asked.into_iter().filter(|e| !cusp.contains(e)) {
                let params = &samples[e.index()].as_ref().expect("sampled").params;
                if saved.is_some() {
                    let ts = requests.iter().filter(|r| r.0 == e).map(|r| r.1);
                    extras[e.index()] = quartered(params, ts);
                    continue;
                }
                let mids = params.windows(2).map(|w| 0.5 * (w[0] + w[1]));
                extras[e.index()].extend(mids);
            }
        }
        let mut split: Vec<EdgeId> = requests.iter().map(|r| r.0).chain(moved).collect();
        split.sort();
        split.dedup();
        let resampled: Vec<(EdgeId, EdgeSamples)> = m.par_map(&split, |m, &e| {
            (
                e,
                discretize_in(body, e, &geoms, &targets, &extras[e.index()], m),
            )
        });
        for (e, s) in resampled {
            // Only the faces meshed are meshed again.
            redo.extend(
                s.faces
                    .iter()
                    .map(|(f, _)| *f)
                    .filter(|f| work[f.index()].is_some()),
            );
            let old = samples[e.index()].replace(s);
            if let Some(s) = &mut saved {
                s.samples.entry(e.index()).or_insert(old);
            }
        }
        redo.sort();
        redo.dedup();
        todo = redo;
        round += 1;
    }
    let mut total: u64 = 0;
    let mut too_large = false;
    for &f in &faces {
        let w = work[f.index()].as_mut().expect("meshed");
        total += w.triangles;
        too_large |= w.too_large;
        if w.fault.is_none()
            && let Some(&(edge, _)) = w.requests.first()
        {
            w.fault = Some(MeshFaultKind::BoundaryNotResolved { edge });
        }
    }
    if m.halted() {
        return Err(Error::Cancelled);
    }
    if too_large || total > params.max_triangles {
        return Err(Error::MeshTooLarge { triangles: total });
    }
    Ok(assemble::assemble(
        body,
        &geoms,
        &samples,
        &work,
        weld.as_deref().map(|w| &w[..]),
    ))
}

/// Whether the point of edge `e` at `t` lies within the tolerance of a
/// vertex the edge ends at.
fn in_its_vertex(body: &Body, e: EdgeId, t: f64) -> bool {
    let edge = &body.edges[e];
    let p = body.curves[edge.curve].point(t);
    [edge.start, edge.end].into_iter().any(|v| {
        let v = &body.vertices[v];
        p.distance(v.point) <= v.tolerance.get()
    })
}

/// The edges of `f`'s loops.
fn face_edges(body: &Body, f: FaceId) -> impl Iterator<Item = EdgeId> + '_ {
    body.face_loops(f)
        .flat_map(|l| body.loop_fins(l).map(|fin| body.fins[fin].edge))
}

/// The body's vertices that coincide, within [`crate::tol::LINEAR_RESOLUTION`],
/// with a lower one, share no edge with it and are used by one face, each mapped (by slot) to the lowest of its group:
/// every other vertex to itself. `None` where no two coincide, as in
/// almost every body. A file can leave two vertices at one point where
/// a face's loops touch (#1253: a contact's flat face between two
/// tangent circles, each loop through a vertex of its own there); the
/// mesh gives them one position and each face's domain one point.
pub(crate) fn coincident(b: &Body) -> Option<Vec<VertexId>> {
    use crate::tol::LINEAR_RESOLUTION;
    let ids: Vec<VertexId> = b.vertices().collect();
    let mut by_x = ids.clone();
    by_x.sort_by(|&p, &q| {
        b.vertices[p]
            .point
            .x
            .total_cmp(&b.vertices[q].point.x)
            .then(p.cmp(&q))
    });
    // Union-find over slots, each root the lowest vertex of its group.
    let mut parent: Vec<usize> = (0..b.vertices.slot_count()).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let mut any = false;
    for (i, &v) in by_x.iter().enumerate() {
        let p = b.vertices[v].point;
        for &w in &by_x[i + 1..] {
            let q = b.vertices[w].point;
            if q.x - p.x > LINEAR_RESOLUTION {
                break;
            }
            // Two ends of one edge (a file's edge shorter than the
            // resolution) aren't a touch: welding them would leave the edge
            // no length.
            let joined = || {
                b.vertex_edges(v).iter().any(|&e| {
                    let x = &b.edges[e];
                    (x.start == v && x.end == w) || (x.start == w && x.end == v)
                })
            };
            // Only a face's own loops touching (#1253): vertices no face
            // uses both of (copies a reference split onto shells of their
            // own) stay apart, each sheet's mesh its own.
            let faces = |x: VertexId| -> Vec<FaceId> {
                let mut f: Vec<FaceId> = b
                    .vertex_edges(x)
                    .iter()
                    .flat_map(|&e| b.edge_fins(e))
                    .map(|fin| b.loops[b.fins[fin].loop_].face)
                    .collect();
                f.sort();
                f.dedup();
                f
            };
            let shared = || {
                let fw = faces(w);
                faces(v).iter().any(|f| fw.contains(f))
            };
            if p.distance(q) <= LINEAR_RESOLUTION && !joined() && shared() {
                let (a, c) = (find(&mut parent, v.index()), find(&mut parent, w.index()));
                if a != c {
                    let (lo, hi) = (a.min(c), a.max(c));
                    parent[hi] = lo;
                    any = true;
                }
            }
        }
    }
    if !any {
        return None;
    }
    let by_slot: std::collections::BTreeMap<usize, VertexId> =
        ids.iter().map(|&v| (v.index(), v)).collect();
    let mut out: Vec<VertexId> = Vec::with_capacity(parent.len());
    for k in 0..parent.len() {
        let r = find(&mut parent, k);
        // A dead slot stands for the first live vertex; nothing asks.
        out.push(
            by_slot
                .get(&r)
                .or(by_slot.get(&k))
                .copied()
                .unwrap_or(ids[0]),
        );
    }
    Some(out)
}

/// Cells per direction a face's box is cut into for the estimate.
const CELLS: usize = 8;

/// A face to estimate: its parameter box (its edges' samples, or its
/// domain when it has none) and its boundary's samples.
struct EstimateBox<'a> {
    g: &'a FaceGeom<'a>,
    range: [[f64; 2]; 2],
    boundary: f64,
}

impl EstimateBox<'_> {
    /// The box cut into [`CELLS`] each way. One bound over a whole NURBS
    /// face can let a derivative's interval reach zero and its turning
    /// rate blow up.
    fn cells(&self) -> impl Iterator<Item = [[f64; 2]; 2]> + '_ {
        let cut = |k: usize, c: usize| {
            let [a, b] = self.range[k];
            let at = |c: usize| a + (b - a) * c as f64 / CELLS as f64;
            [at(c), at(c + 1)]
        };
        (0..CELLS * CELLS).map(move |n| [cut(0, n / CELLS), cut(1, n % CELLS)])
    }
}

/// Every face's box to estimate; none for a face without a finite one.
fn boxes<'a>(
    faces: &[FaceId],
    geoms: &'a [Option<FaceGeom<'a>>],
    samples: &[Option<EdgeSamples>],
) -> Vec<EstimateBox<'a>> {
    let mut out = Vec::with_capacity(faces.len());
    for &f in faces {
        let g = geoms[f.index()].as_ref().expect("live face");
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        let mut boundary = 0.0;
        for s in samples.iter().flatten() {
            if let Some(uv) = s.uv_on(f) {
                boundary += uv.len() as f64;
                for p in uv {
                    for (k, x) in [p.x, p.y].into_iter().enumerate() {
                        lo[k] = lo[k].min(x);
                        hi[k] = hi[k].max(x);
                    }
                }
            }
        }
        let range: [[f64; 2]; 2] = core::array::from_fn(|k| {
            let [d0, d1] = g.domain[k];
            if g.periods[k].is_some() || lo[k] > hi[k] {
                [d0, d1]
            } else {
                [lo[k], hi[k]]
            }
        });
        if range.iter().all(|r| r[0].is_finite() && r[1].is_finite()) {
            out.push(EstimateBox { g, range, boundary });
        }
    }
    out
}

/// A count of triangles from an estimate.
fn counted(total: f64) -> u64 {
    if total.is_finite() && total < u64::MAX as f64 {
        total as u64
    } else {
        u64::MAX
    }
}

/// A rough count of the triangles a body's mesh will have, from the
/// bounds over each face's box: equilateral triangles at the size the
/// chord allows (`M R² / 2 = chord`, area `1.3 R²`), the turn the angle
/// allows, and the edge limit, plus two per boundary sample. It bounds the
/// box cell by cell (halving cells whose bounds were loose, see
/// [`cell_estimate`]) and errs high; it is there to refuse a runaway
/// request before meshing, not to predict exactly.
///
/// Once `m` is halted it stops at the next cell, or the next patch of a
/// spline's cell (#2673), and what it answers means nothing.
fn estimate(boxes: &[EstimateBox], params: &MeshParams, m: &Meter) -> u64 {
    let mut total: f64 = 0.0;
    for b in boxes {
        if m.halted() {
            break;
        }
        let face: f64 = b
            .cells()
            .map(|c| cell_estimate(b.g, c, params, 0, m))
            .fold(0.0, |a, x| a + x);
        total += face + 2.0 * b.boundary;
    }
    counted(total)
}

/// Cells [`closer_estimate`] may halve.
const LOOKS: usize = 4096;

/// How often it may halve one cell of the first cut.
const LOOK_DEPTH: u32 = 40;

/// A second estimate for a mesh [`estimate`] would refuse (#2459). A
/// spline fitted on hundreds of knots may bend hard over a hundred
/// thousandth of its length (a ruled chamfer's rails), and the bounds over
/// a cell hold the hardest bend anywhere in it, so the first estimate came
/// to a hundred times the mesh: its quarters, five deep, never set such a
/// bend apart. Here the cell estimated highest is always the next halved,
/// in the one direction that lowers its estimate more, while that takes a
/// quarter off it. It stops once the sum is within the most triangles
/// allowed, so what it answers then is no closer than it need be.
///
/// Only a mesh about to be refused pays for it, and every other is made
/// and charged as it was. Meshing stops at the most triangles whatever
/// was estimated. Halted, it stops as [`estimate`] does.
fn closer_estimate(boxes: &[EstimateBox], params: &MeshParams, m: &Meter) -> u64 {
    /// A cell to halve: the highest estimate first, then the earliest.
    struct Cell {
        here: f64,
        order: usize,
        face: usize,
        cell: [[f64; 2]; 2],
        depth: u32,
    }
    impl PartialEq for Cell {
        fn eq(&self, o: &Self) -> bool {
            self.cmp(o).is_eq()
        }
    }
    impl Eq for Cell {}
    impl PartialOrd for Cell {
        fn partial_cmp(&self, o: &Self) -> Option<core::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for Cell {
        fn cmp(&self, o: &Self) -> core::cmp::Ordering {
            self.here.total_cmp(&o.here).then(o.order.cmp(&self.order))
        }
    }
    let of = |face: usize, cell| {
        let _ = m.charge(1);
        let x = estimate_once(boxes[face].g, cell, params, m);
        // Not a number is no estimate: as high as can be.
        if x.is_nan() { f64::INFINITY } else { x }
    };
    // The finite estimates' sum, and how many aren't finite.
    let boundary: f64 = boxes.iter().map(|b| 2.0 * b.boundary).sum();
    let mut total = boundary;
    let mut wild = 0usize;
    // The finite estimates of cells no longer in the heap.
    let mut settled = 0.0f64;
    let mut heap = std::collections::BinaryHeap::new();
    let mut order = 0;
    for (face, b) in boxes.iter().enumerate() {
        for cell in b.cells() {
            let here = of(face, cell);
            if here.is_finite() {
                total += here;
            } else {
                wild += 1;
            }
            heap.push(Cell {
                here,
                order,
                face,
                cell,
                depth: 0,
            });
            order += 1;
        }
    }
    let sum = |heap: &std::collections::BinaryHeap<Cell>, rest: f64| {
        let finite = heap.iter().map(|c| c.here).filter(|x| x.is_finite());
        finite.fold(rest, |a, x| a + x)
    };
    let within = |total: f64, wild: usize| wild == 0 && counted(total) <= params.max_triangles;
    for _ in 0..LOOKS {
        if m.halted() {
            break;
        }
        if within(total, wild) {
            // Added up afresh: what a huge cell's estimate rounded off the
            // running sum doesn't come back when the cell is halved.
            total = sum(&heap, boundary + settled);
            if within(total, wild) {
                break;
            }
        }
        let Some(Cell {
            here,
            face,
            cell,
            depth,
            ..
        }) = heap.pop()
        else {
            break;
        };
        let mut settle = || {
            if here.is_finite() {
                settled += here;
            }
        };
        if depth == LOOK_DEPTH {
            settle();
            continue;
        }
        // Halved each way: how many of the halves aren't finite, their
        // sum, and them.
        let halved = |k: usize| {
            let mid = (cell[k][0] + cell[k][1]) / 2.0;
            let half = |r: [f64; 2]| {
                let mut c = cell;
                c[k] = r;
                (of(face, c), c)
            };
            let halves = [half([cell[k][0], mid]), half([mid, cell[k][1]])];
            let wild = halves.iter().filter(|h| !h.0.is_finite()).count();
            let sum: f64 = halves.iter().map(|h| h.0).filter(|x| x.is_finite()).sum();
            (wild, sum, halves)
        };
        let (u, v) = (halved(0), halved(1));
        let best = if (v.0, v.1) < (u.0, u.1) { v } else { u };
        if here.is_finite() && (best.0 > 0 || best.1 > 0.75 * here) {
            // Its bounds are as close as halving gets them.
            settle();
            continue;
        }
        if here.is_finite() {
            total -= here;
        } else {
            wild -= 1;
        }
        total += best.1;
        wild += best.0;
        for (here, cell) in best.2 {
            heap.push(Cell {
                here,
                order,
                face,
                cell,
                depth: depth + 1,
            });
            order += 1;
        }
    }
    if wild > 0 {
        u64::MAX
    } else {
        counted(sum(&heap, boundary + settled))
    }
}

/// How deep [`cell_estimate`] halves a cell whose estimate is large.
const ESTIMATE_DEPTH: u32 = 5;

/// A cell's estimate past which it is halved both ways and estimated
/// again: bounds over a wide cell can be far looser than over its parts
/// (a sweep's turning rates, bounded in axes it lies askew to).
const ESTIMATE_SPLIT: f64 = 4096.0;

/// The triangles [`estimate`] expects over one cell of a face's box: its
/// own estimate, or where that is past [`ESTIMATE_SPLIT`] and its
/// quarters' estimates come to less than half of it (the bounds over the
/// cell were loose), the sum of theirs, each estimated the same way.
fn cell_estimate(
    g: &FaceGeom,
    cell: [[f64; 2]; 2],
    params: &MeshParams,
    depth: u32,
    m: &Meter,
) -> f64 {
    // A cell estimated.
    let _ = m.charge(1);
    let here = estimate_once(g, cell, params, m);
    if here.is_nan() || here <= ESTIMATE_SPLIT || depth == ESTIMATE_DEPTH {
        return here;
    }
    let mid = |k: usize| (cell[k][0] + cell[k][1]) / 2.0;
    let (mu, mv) = (mid(0), mid(1));
    let quarters: Vec<[[f64; 2]; 2]> = [[cell[0][0], mu], [mu, cell[0][1]]]
        .into_iter()
        .flat_map(|u| [[cell[1][0], mv], [mv, cell[1][1]]].map(|v| [u, v]))
        .collect();
    let parts: f64 = quarters
        .iter()
        .map(|&q| estimate_once(g, q, params, m))
        .sum();
    if parts.is_nan() || parts >= here / 2.0 {
        return here.min(parts);
    }
    quarters
        .into_iter()
        .map(|q| cell_estimate(g, q, params, depth + 1, m))
        .sum()
}

/// [`cell_estimate`] from the bounds over the cell alone. It polls `m`
/// before each patch of a spline, charging nothing; halted, it answers
/// nought, which [`cell_estimate`] halves no further.
fn estimate_once(g: &FaceGeom, cell: [[f64; 2]; 2], params: &MeshParams, m: &Meter) -> f64 {
    let stop = || m.poll().is_err();
    if stop() {
        return 0.0;
    }
    let (su, sv) = (cell[0][1] - cell[0][0], cell[1][1] - cell[1][0]);
    let area = su * g.metric.a * sv * g.metric.b;
    let bound = match g.surface {
        Surface::Nurbs(n) => match n.derivative_bounds_until(cell, stop) {
            Some((b, _)) => b,
            None => return 0.0,
        },
        other => other.derivative_bound(cell),
    };
    let second = bound::second_derivative(&bound, g.metric);
    let chord = area * second / (2.6 * params.chord);
    let turn = |rate: f64, span: f64| {
        if rate.is_finite() {
            (rate * span / params.angle).ceil()
        } else {
            1.0
        }
    };
    let angle = 2.0 * turn(bound.turn_u, su) * turn(bound.turn_v, sv);
    let edge = params.max_edge.map_or(0.0, |e| area / (0.43 * e * e));
    let mut most = chord.max(angle);
    // Only a large estimate is worth a jet enclosure to cap.
    if most > SMALL_PIECES_FROM {
        most = most.min(small_pieces(g, cell, params, m));
    }
    most.max(edge)
}

/// A cell's estimate past which [`small_pieces`] caps it.
const SMALL_PIECES_FROM: f64 = 1024.0;

/// The most triangles refinement can make over a cell before every piece
/// passes the small-piece test (`bound::small_enough`: its diameter plus
/// `|S_u| Δu + |S_v| Δv` within the chord), which also clears the angle
/// test's waiver: pieces whose reach each way is a quarter of the chord
/// pass, and bisection stops them no smaller than half that, so at most
/// `8 |S_u| Δu / chord` of them along `u` (likewise `v`), two triangles
/// each. Where the second derivatives or the normal's turn are bounded
/// loosely (a ruled chamfer whose rails nearly meet, issue #371) the
/// estimate is no more than this; infinite where the first derivatives
/// can't be enclosed, or `m` is halted.
fn small_pieces(g: &FaceGeom, cell: [[f64; 2]; 2], params: &MeshParams, m: &Meter) -> f64 {
    use crate::geom::sheet::{Sheet, from_parts};
    let jets = match g.surface {
        Surface::Nurbs(n) => n.jet_box_until(cell, || m.poll().is_err()).map(from_parts),
        other => Sheet::of(other).jet_box(cell),
    };
    let Some(jets) = jets else {
        return f64::INFINITY;
    };
    let along = |k: usize| {
        let speed = crate::math::sqrt(
            (0..3)
                .map(|c| jets[c].d[k].mag() * jets[c].d[k].mag())
                .sum(),
        );
        let n = (8.0 * speed * (cell[k][1] - cell[k][0]) / params.chord).ceil();
        if n.is_finite() {
            n.max(1.0)
        } else {
            f64::INFINITY
        }
    };
    2.0 * along(0) * along(1)
}

/// Meshes one face from its edges' samples.
/// The chords between boundary points (see [`refine::chords`]) drawn
/// inside one face and also in another (inside it or as a loop segment),
/// and the faces they are drawn inside.
fn shared_chords(
    body: &Body,
    faces: &[FaceId],
    work: &[Option<FaceWork>],
) -> Vec<(Chord, Vec<FaceId>)> {
    let _ = body;
    let mut all: Vec<(Chord, FaceId, bool)> = faces
        .iter()
        .copied()
        .filter_map(|f| work[f.index()].as_ref()?.domain.as_ref().map(|d| (f, d)))
        .flat_map(|(f, d)| {
            refine::chords(d)
                .into_iter()
                .map(move |(c, fixed)| (c, f, fixed))
        })
        .collect();
    all.sort();
    let mut out: Vec<(Chord, Vec<FaceId>)> = Vec::new();
    for group in all.chunk_by(|a, b| a.0 == b.0) {
        let mut faces: Vec<FaceId> = group.iter().map(|x| x.1).collect();
        faces.dedup();
        let inside: Vec<FaceId> = group.iter().filter(|x| !x.2).map(|x| x.1).collect();
        if !inside.is_empty() && faces.len() > 1 {
            out.push((group[0].0, inside));
        }
    }
    out
}

// the round's state, passed as it is
#[allow(clippy::too_many_arguments)]
fn mesh_face(
    b: &Body,
    g: &FaceGeom,
    samples: &[Option<EdgeSamples>],
    t: &Targets,
    cap: u64,
    split: &[Chord],
    round: usize,
    m: &Meter,
) -> FaceWork {
    let strips = round >= STRIP_AFTER;
    let mut w = FaceWork {
        domain: None,
        strip: None,
        fault: None,
        stalled_edge: false,
        requests: Vec::new(),
        cusp: Vec::new(),
        too_large: false,
        triangles: 0,
        turns: Vec::new(),
    };
    let mut edges: Vec<EdgeId> = b
        .face_loops(g.face)
        .flat_map(|l| b.loop_fins(l).map(|f| b.fins[f].edge))
        .collect();
    edges.sort();
    edges.dedup();
    for &e in &edges {
        let s = samples[e.index()].as_ref().expect("sampled");
        if s.off.contains(&g.face) {
            w.fault = Some(MeshFaultKind::EdgeOffSurface { edge: e });
            return w;
        }
        if s.stalled {
            w.stalled_edge = true;
            w.fault = Some(MeshFaultKind::RefinementStalled);
            return w;
        }
    }
    // Refinement's floor (see `refine::refine_pass`), or an edge's tube.
    let floor = t.waive / 16.0;
    let reach = |e: EdgeId| floor.max(2.0 * b.edges[e].tolerance.get());
    // A face whose loops make no region as gathered tries once more with
    // its tolerant corners at the arriving edges' ends (#483); every face
    // that built its region builds it as before.
    let gathered = gather(b, g, samples);
    if !charge_domain(m, &gathered, round) {
        w.fault = Some(MeshFaultKind::RefinementStalled);
        return w;
    }
    let built: Result<Domain, BadDomain> =
        Domain::with_requests(g, &gathered, &reach, &mut w.requests, &mut w.cusp).or_else(|e| {
            let loops: Loops = gather_at_corners(b, g, samples).ok_or(e)?;
            let mut requests = Vec::new();
            let d = Domain::with_requests(g, &loops, &reach, &mut requests, &mut Vec::new())?;
            w.requests.clear();
            Ok(d)
        });
    let fixed = |a: Anchor| match a {
        Anchor::Vertex(v) => b.vertices[v].point,
        Anchor::Sample(e, k) => samples[e.index()].as_ref().expect("sampled").points[k as usize],
        Anchor::Free => unreachable!("free points have no fixed position"),
    };
    let Ok(mut d) = built else {
        // A face narrower than the chord whose loops make no region is
        // drawn as a strip, once a round of its requests hasn't settled
        // it (#598).
        if strips && let Some(s) = strip::strip(g, &gathered, &fixed, t) {
            w.requests.clear();
            w.triangles = s.triangles.len() as u64;
            w.strip = Some(s);
            return w;
        }
        // A face of no width bounds nothing: it meshes as no triangles
        // (no domain and no fault), not as a hole (#796).
        if !no_width(b, g.face, samples, t) {
            w.fault = Some(MeshFaultKind::BadDomain);
        }
        return w;
    };
    // A tolerant boundary point's tube, for the angle test's waiver: an
    // edge's samples take its tolerance, a vertex its own, each only where
    // the edge is curved (mass's strips along curved edges cover what lies
    // in them).
    let curved = |e: EdgeId| !matches!(b.curves[b.edges[e].curve], Curve::Line(_));
    let tube = |a: Anchor| match a {
        Anchor::Sample(e, _) if curved(e) => b.edges[e].tolerance.get(),
        Anchor::Vertex(v) => edges
            .iter()
            .filter(|&&e| {
                curved(e) && (g.canon(b.edges[e].start) == v || g.canon(b.edges[e].end) == v)
            })
            .map(|&e| {
                b.edges[e]
                    .tolerance
                    .get()
                    .max(b.vertices[v].tolerance.get())
            })
            .fold(0.0, f64::max),
        _ => 0.0,
    };
    let r = refine_in(&mut d, g, t, &fixed, &tube, cap, split, m);
    w.triangles = d.inside.iter().filter(|&&x| x).count() as u64;
    match r.stop {
        Some(Stop::TooLarge) => w.too_large = true,
        Some(Stop::Stalled) => w.fault = Some(MeshFaultKind::RefinementStalled),
        None => {}
    }
    w.requests = r.requests;
    w.turns = r.turns;
    w.domain = Some(d);
    w
}

/// Charges a face's domain build by its boundary points, from the round
/// edges start being halved all along ([`HALVE_AFTER`]): each round then
/// doubles them, and a budget or a cancel stops the round in the build,
/// not after it (#1602). Earlier rounds stay uncharged, so the units every
/// other mesh spends (and the goldens that hold them) are as they were.
/// False once the meter has halted.
fn charge_domain(m: &Meter, loops: &Loops, round: usize) -> bool {
    if round < HALVE_AFTER {
        return true;
    }
    let points = loops.rings.iter().map(Vec::len).sum::<usize>() + loops.lone.len();
    m.charge(points as u64).is_ok()
}

/// Whether face `f` is a face of no width: one loop of two edges between
/// the same two vertices, each edge's samples within the edges'
/// tolerances (and the samples' chord) of the other's, as a file can
/// leave between two faces that meet along an edge (#796). Its loops make
/// no region of its parameter plane, and it covers nothing a mesh would
/// draw. Two arcs of one circle around a disc aren't one: each lies far
/// from the other's samples.
fn no_width(b: &Body, f: FaceId, samples: &[Option<EdgeSamples>], t: &Targets) -> bool {
    let mut loops = b.face_loops(f);
    let (Some(l), None) = (loops.next(), loops.next()) else {
        return false;
    };
    let fins: Vec<_> = b.loop_fins(l).collect();
    let [x, y] = fins[..] else {
        return false;
    };
    let (ex, ey) = (b.fins[x].edge, b.fins[y].edge);
    let (a, c) = (&b.edges[ex], &b.edges[ey]);
    let ends = |e: &crate::topo::Edge| [e.start.min(e.end), e.start.max(e.end)];
    if ex == ey || a.start == a.end || ends(a) != ends(c) {
        return false;
    }
    let reach = a.tolerance.get() + c.tolerance.get() + t.chord + LINEAR_RESOLUTION;
    let points = |e: EdgeId| &samples[e.index()].as_ref().expect("sampled").points;
    // Every point of `p` within `reach` of the polyline `q`.
    let near = |p: &[Point3], q: &[Point3]| {
        p.iter().all(|&o| {
            q.windows(2).any(|s| {
                let d = s[1] - s[0];
                let len2 = d.dot(d);
                let k = if len2 > 0.0 {
                    ((o - s[0]).dot(d) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (s[0] + d * k).distance(o) <= reach
            })
        })
    };
    near(points(ex), points(ey)) && near(points(ey), points(ex))
}

#[cfg(test)]
mod tests;
