//! The healed shape into a body: laid out, built through Euler operators,
//! named, checked.

use super::names::Names;
use super::pcurves::{Found, MaybePcurves, Pcurves};
use super::{HealOptions, HealReport, Loop, Shape};
use crate::check::{self, Fault};
use crate::layout::{self, BuildError, Layout, Plan};
use crate::name::{Event, ImportRole, Journal, Name, OpKey, Role};
use crate::tol::LINEAR_RESOLUTION;
use crate::topo::{Body, EntityId, Sense};
use crate::{Error, HealError, TopologyError};

/// Every edge used twice.
pub(super) fn uses(s: &Shape, names: &Names) -> Result<(), Error> {
    let mut senses: Vec<Vec<Sense>> = vec![Vec::new(); s.edges.len()];
    for f in &s.faces {
        for l in &f.loops {
            if let Loop::Edges(list) = l {
                for u in list {
                    senses[u.edge].push(u.sense);
                }
            }
        }
    }
    let mut free: Vec<Name> = (0..s.edges.len())
        .filter(|&e| senses[e].len() == 1)
        .map(|e| names.edges[e])
        .collect();
    if !free.is_empty() {
        free.sort();
        return Err(HealError::OpenShell { free_edges: free }.into());
    }
    let at = (0..s.edges.len())
        .filter(|&e| senses[e].len() > 2)
        .map(|e| names.edges[e])
        .min();
    at.map_or(Ok(()), |at| Err(HealError::NonManifold { at }.into()))
}

/// Every edge of a sheet used once (laminar) or twice.
pub(super) fn uses_sheet(s: &Shape, names: &Names) -> Result<(), Error> {
    let mut count = vec![0_usize; s.edges.len()];
    for f in &s.faces {
        for l in &f.loops {
            if let Loop::Edges(list) = l {
                for u in list {
                    count[u.edge] += 1;
                }
            }
        }
    }
    let at = (0..s.edges.len())
        .filter(|&e| count[e] > 2)
        .map(|e| names.edges[e])
        .min();
    at.map_or(Ok(()), |at| Err(HealError::NonManifold { at }.into()))
}

/// The scaffold names' role: every entity is renamed afterwards.
const ROLE: Role = Role::Import(ImportRole::Face);

/// A solid as the shape's faces: its outer shell's, then each cavity's.
pub(super) type SolidFaces = (Vec<usize>, Vec<Vec<usize>>);

/// The shape built through Euler operators and renamed with its import
/// names: each connected piece a solid of its own, or as `solids` says
/// (an outer shell and its cavities, each the shape's faces). Not yet
/// checked: see [`finish`].
pub(super) fn assemble(
    key: OpKey,
    s: &Shape,
    names: &Names,
    pcurves: &Pcurves,
    solids: Option<&[SolidFaces]>,
) -> Result<Body, Error> {
    let order = Order::new(names);
    let layout = lay_out(s, names, &order, &|k, l, i| Some(&pcurves[k][l][i]));
    let fail = |e: BuildError| failure(s, names, &order, e);
    let plan = Plan::new(&layout).map_err(fail)?;
    // Solids in the order of their outer shells' least face, each with
    // its cavities in the same order.
    let laid = |faces: &[usize]| -> Vec<usize> {
        let mut x: Vec<usize> = faces.iter().map(|&f| order.fpos[f]).collect();
        x.sort_unstable();
        x
    };
    let mut groups: Vec<SolidFaces> = match solids {
        None => plan.shells().into_iter().map(|x| (x, Vec::new())).collect(),
        Some(list) => list
            .iter()
            .map(|(outer, voids)| {
                let mut v: Vec<Vec<usize>> = voids.iter().map(|x| laid(x)).collect();
                v.sort();
                (laid(outer), v)
            })
            .collect(),
    };
    groups.sort();
    let mut shells: Vec<Vec<usize>> = Vec::new();
    let mut outer_of: Vec<Option<usize>> = Vec::new();
    for (outer, voids) in groups {
        let o = shells.len();
        for (i, faces) in core::iter::once(outer).chain(voids).enumerate() {
            shells.push(faces);
            outer_of.push((i > 0).then_some(o));
        }
    }
    let built = plan.build(key, ROLE, &shells, &outer_of).map_err(fail)?;
    Ok(named(built, names, &order))
}

/// The shape built as a sheet ([`layout::build_sheet`]): every piece a
/// shell in the void region, its once-used edges laminar, renamed with
/// its import names as [`assemble`] renames solids. Not yet checked.
pub(super) fn assemble_sheet(
    key: OpKey,
    s: &Shape,
    names: &Names,
    pcurves: &Pcurves,
) -> Result<Body, Error> {
    let order = Order::new(names);
    let layout = lay_out(s, names, &order, &|k, l, i| Some(&pcurves[k][l][i]));
    let built =
        layout::build_sheet(&layout, key, ROLE).map_err(|e| failure(s, names, &order, e))?;
    Ok(named(built, names, &order))
}

/// The shape built as a sheet as [`assemble_sheet`] builds it, each use
/// with the pcurve found for it, or none: a reference's (see
/// [`super::reference`]). Not checked: a reference passes
/// [`check::check_topology`] alone.
pub(super) fn assemble_reference(
    key: OpKey,
    s: &Shape,
    names: &Names,
    pcurves: &MaybePcurves,
) -> Result<Body, Error> {
    let order = Order::new(names);
    let layout = lay_out(s, names, &order, &|k, l, i| pcurves[k][l][i].as_ref());
    let built =
        layout::build_sheet(&layout, key, ROLE).map_err(|e| failure(s, names, &order, e))?;
    Ok(named(built, names, &order))
}

/// The refusal for a layout that couldn't be built: where it isn't
/// manifold, the shape's vertex there, else the first face.
fn failure(s: &Shape, names: &Names, order: &Order, e: BuildError) -> Error {
    match e {
        BuildError::NonManifold { at, faces } => {
            let v = s.vertices.iter().position(|v| v.point == at);
            HealError::NonManifold {
                at: v.map_or(names.faces[order.faces[faces[0]]], |v| names.vertices[v]),
            }
            .into()
        }
        BuildError::Inconsistent => Error::Topology(TopologyError::Inconsistent),
    }
}

/// A built layout's body, its geometry renumbered and its entities named
/// with the shape's import names.
fn named(built: layout::Built, names: &Names, order: &Order) -> Body {
    let mut body = built.body;
    renumber_geometry(&mut body);
    body.set_recipes(true);
    for (k, &f) in built.faces.iter().enumerate() {
        body.rename(EntityId::Face(f), names.faces[order.faces[k]]);
    }
    for (&g, &e) in &built.edges {
        body.rename(EntityId::Edge(e), names.edges[order.edges[g]]);
    }
    for (&g, &v) in &built.vertices {
        body.rename(EntityId::Vertex(v), names.vertices[order.vertices[g]]);
    }
    body
}

/// The built body checked, its tolerances held to the cap, with the
/// journal of what it created and the report of its tolerances and
/// approximated faces.
pub(super) fn finish(
    body: Body,
    s: &Shape,
    names: &Names,
    options: &HealOptions,
) -> Result<(Body, Journal, HealReport), Error> {
    let mut report = HealReport::default();
    for (k, f) in s.faces.iter().enumerate() {
        if f.tolerance > options.tolerance_cap {
            return Err(HealError::GapTooLarge {
                entity: names.faces[k],
                gap: f.tolerance,
            }
            .into());
        }
        if f.tolerance > 0.0 {
            report.approximated.push((names.faces[k], f.tolerance));
        }
    }
    report.approximated.sort_by_key(|x| x.0);
    let faults = check::check(&body);
    if let Some(f) = faults.first() {
        return Err(fault(&body, f));
    }
    // Gaps the tolerances had to grow to cover, past the cap.
    let mut over: Vec<(Name, f64)> = Vec::new();
    for e in body.edges() {
        over.push((body.edges[e].name, body.edges[e].tolerance.get()));
    }
    for v in body.vertices() {
        over.push((body.vertices[v].name, body.vertices[v].tolerance.get()));
    }
    over.retain(|x| x.1 > options.tolerance_cap);
    if let Some(&(entity, gap)) = over.iter().min_by_key(|x| x.0) {
        return Err(HealError::GapTooLarge { entity, gap }.into());
    }
    let mut journal = Journal::new();
    for f in body.faces() {
        journal.push(Event::Created(body.faces[f].name));
    }
    for e in body.edges() {
        journal.push(Event::Created(body.edges[e].name));
    }
    for v in body.vertices() {
        journal.push(Event::Created(body.vertices[v].name));
    }
    for e in body.edges() {
        let t = body.edges[e].tolerance.get();
        if t > LINEAR_RESOLUTION {
            report.tolerances.push((body.edges[e].name, t));
        }
    }
    for v in body.vertices() {
        let t = body.vertices[v].tolerance.get();
        if t > LINEAR_RESOLUTION {
            report.tolerances.push((body.vertices[v].name, t));
        }
    }
    report.tolerances.sort_by_key(|x| x.0);
    Ok((body, journal, report))
}

/// Puts the body's geometry in the order of what uses it: surfaces by
/// face, curves by edge, pcurves by fin. The body then doesn't depend on
/// the order of the shape's arrays or where its loops started.
fn renumber_geometry(b: &mut Body) {
    use crate::topo::{Arena, Curve2Id, CurveId, SurfaceId};
    use std::collections::BTreeMap;
    let mut surfaces: Arena<SurfaceId, _> = Arena::default();
    let mut map: BTreeMap<SurfaceId, SurfaceId> = BTreeMap::new();
    for f in b.faces().collect::<Vec<_>>() {
        let old = b.faces[f].surface;
        let new = *map
            .entry(old)
            .or_insert_with(|| surfaces.push(b.surfaces[old].clone()));
        b.faces[f].surface = new;
    }
    b.surfaces = surfaces;
    let mut curves: Arena<CurveId, _> = Arena::default();
    let mut map: BTreeMap<CurveId, CurveId> = BTreeMap::new();
    for e in b.edges().collect::<Vec<_>>() {
        let old = b.edges[e].curve;
        let new = *map
            .entry(old)
            .or_insert_with(|| curves.push(b.curves[old].clone()));
        b.edges[e].curve = new;
    }
    b.curves = curves;
    let mut curves2: Arena<Curve2Id, _> = Arena::default();
    let mut map: BTreeMap<Curve2Id, Curve2Id> = BTreeMap::new();
    for f in b.fins().collect::<Vec<_>>() {
        if let Some(mut p) = b.fins[f].pcurve {
            let old = p.curve;
            p.curve = *map
                .entry(old)
                .or_insert_with(|| curves2.push(b.curves2[old].clone()));
            b.fins[f].pcurve = Some(p);
        }
    }
    b.curves2 = curves2;
}

/// Where each of the shape's vertices, edges and faces goes in the
/// layout: in the order of their names, so the body built doesn't depend
/// on the order of the shape's arrays.
struct Order {
    vertices: Vec<usize>,
    edges: Vec<usize>,
    faces: Vec<usize>,
    vpos: Vec<usize>,
    epos: Vec<usize>,
    fpos: Vec<usize>,
}

impl Order {
    fn new(names: &Names) -> Self {
        let sorted = |list: &[Name]| {
            let mut o: Vec<usize> = (0..list.len()).collect();
            o.sort_by_key(|&i| list[i]);
            let mut pos = vec![0; list.len()];
            for (k, &i) in o.iter().enumerate() {
                pos[i] = k;
            }
            (o, pos)
        };
        let (vertices, vpos) = sorted(&names.vertices);
        let (edges, epos) = sorted(&names.edges);
        let (faces, fpos) = sorted(&names.faces);
        Self {
            vertices,
            edges,
            faces,
            vpos,
            epos,
            fpos,
        }
    }
}

/// The shape as a layout, in the order of `order`: its geometry as it is,
/// the pcurves found, tolerances at least the resolution (an edge's and
/// its vertices' covering the faces they bound and their pcurves'
/// bounds, and an edge's its curve's ends off its vertices on top of
/// that: a pcurve's image there is as far from the vertex as both
/// together), each face's loops in the order of the least name on them,
/// each loop starting at its least-named edge.
fn lay_out<'p>(
    s: &Shape,
    names: &Names,
    order: &Order,
    pcurve: &dyn Fn(usize, usize, usize) -> Option<&'p Found>,
) -> Layout {
    let mut out = Layout {
        surfaces: s.surfaces.clone(),
        curves: s.curves.clone(),
        ..Layout::default()
    };
    let mut edge_tol: Vec<f64> = s.edges.iter().map(|e| e.tolerance).collect();
    let mut vertex_tol: Vec<f64> = s.vertices.iter().map(|v| v.tolerance).collect();
    for &k in &order.faces {
        let f = &s.faces[k];
        let mut loops: Vec<(Name, layout::Boundary)> = Vec::new();
        for (l, lp) in f.loops.iter().enumerate() {
            match lp {
                Loop::Vertex(v) => {
                    vertex_tol[*v] = vertex_tol[*v].max(f.tolerance);
                    loops.push((names.vertices[*v], layout::Boundary::Lone(order.vpos[*v])));
                }
                Loop::Edges(list) => {
                    let first = (0..list.len())
                        .min_by_key(|&i| names.edges[list[i].edge])
                        .expect("a loop has edges");
                    let mut arcs = Vec::new();
                    for m in 0..list.len() {
                        let i = (first + m) % list.len();
                        let u = list[i];
                        let e = &s.edges[u.edge];
                        let found = pcurve(k, l, i);
                        let bound = found.map_or(0.0, |x| x.2);
                        edge_tol[u.edge] = edge_tol[u.edge].max(f.tolerance).max(bound);
                        for v in [e.start, e.end] {
                            vertex_tol[v] = vertex_tol[v].max(f.tolerance);
                        }
                        let pcurve = found.map(|(c2, map, _)| {
                            out.curves2.push(c2.clone());
                            (out.curves2.len() - 1, *map)
                        });
                        arcs.push(layout::Use {
                            edge: order.epos[u.edge],
                            sense: u.sense,
                            pcurve,
                        });
                    }
                    loops.push((names.edges[list[first].edge], layout::Boundary::Arcs(arcs)));
                }
            }
        }
        loops.sort_by_key(|x| x.0);
        out.faces.push(layout::Face {
            surface: f.surface,
            sense: f.sense,
            loops: loops.into_iter().map(|x| x.1).collect(),
        });
    }
    out.vertices = order
        .vertices
        .iter()
        .map(|&v| layout::Vertex {
            point: s.vertices[v].point,
            tolerance: vertex_tol[v].max(LINEAR_RESOLUTION),
        })
        .collect();
    for (g, e) in s.edges.iter().enumerate() {
        let c = &s.curves[e.curve];
        let ends = c
            .point(e.interval[0])
            .distance(s.vertices[e.start].point)
            .max(c.point(e.interval[1]).distance(s.vertices[e.end].point));
        // What layout covers anyway: rounding at the joints.
        if ends > 1e-12 {
            edge_tol[g] = edge_tol[g].max(LINEAR_RESOLUTION) + ends * 1.0001 + 1e-12;
        }
    }
    out.edges = order
        .edges
        .iter()
        .map(|&g| {
            let e = &s.edges[g];
            layout::Edge {
                start: order.vpos[e.start],
                end: order.vpos[e.end],
                curve: e.curve,
                interval: e.interval,
                tolerance: edge_tol[g].max(LINEAR_RESOLUTION),
            }
        })
        .collect();
    out
}

/// The refusal for the first fault the built body has.
pub(super) fn fault(b: &Body, f: &Fault) -> Error {
    let face = |f: crate::topo::FaceId| b.faces[f].name;
    let gap = |entity: Name, gap: f64| HealError::GapTooLarge { entity, gap }.into();
    match *f {
        Fault::VertexOffCurve {
            vertex, distance, ..
        }
        | Fault::VertexOffSurface {
            vertex, distance, ..
        } => gap(b.vertices[vertex].name, distance),
        Fault::EdgeOffSurface { edge, distance, .. } => gap(b.edges[edge].name, distance),
        Fault::PcurveOffEdge { fin, .. } => {
            let fin = &b.fins[fin];
            HealError::NoPcurve {
                edge: b.edges[fin.edge].name,
                face: face(b.loops[fin.loop_].face),
            }
            .into()
        }
        Fault::Loopless { face: f } | Fault::NoArea { face: f } => {
            HealError::BadDomain { face: face(f) }.into()
        }
        Fault::FaceInsideOut { face: f } => HealError::Misoriented { at: face(f) }.into(),
        Fault::NotOutward { region } => {
            let at = b
                .region_shells(region)
                .flat_map(|s| b.shell_faces(s))
                .map(face)
                .min()
                .unwrap_or(Name::from_u128(0));
            HealError::Misoriented { at }.into()
        }
        Fault::OutsideSizeBox { .. } => Error::OutsideSizeBox,
        _ => Error::Topology(TopologyError::Inconsistent),
    }
}
