//! Bodies from a layout: faces bounded by loops of edges, as plain data,
//! built through Euler operators.
//!
//! A [`Layout`] holds geometry in arrays and faces whose loops are runs of
//! edges or lone vertices. Every edge must have exactly two uses of
//! opposite sense, and the faces around every vertex must form one fan;
//! otherwise the result would be non-manifold and is refused. The fans
//! fix each vertex's rotation: the cyclic order of the edge ends at it.
//!
//! Each shell (faces joined by edges) is grown one connected component
//! of its edge graph at a time. The first starts from a vertex made by
//! MVFS (or MVS in an outer shell's region); each later one from a vertex
//! made by MVR in the face that holds another loop of a face it shares.
//! A spanning tree of the component is grown by MEV (or [`mev_reversed`]
//! where the edge's curve runs into the tree), each edge inserted at the
//! corner its rotation calls for, the first along the loop the component
//! starts from, so every later MEF keeps the older loops on that loop's
//! side. The other edges close faces by MEF, join loops of one face by
//! MEKR, or (two faces of a handle) KFMRH then MEKR. Loops of one face
//! left on separate faces are then merged into it by KFMRH, and faces get
//! their surfaces, fins their pcurves, and edges and vertices their
//! tolerances, grown to cover the gap between a curve's end and its
//! vertex.
//!
//! Which shells are voids, and in which region, is the caller's to say:
//! booleans find out by building every shell as a solid of its own first
//! (see [`crate::boolean`]); an import is told by its file.
//!
//! [`build_sheet`] builds a sheet: edges may have one use (laminar, on a
//! boundary). Each boundary is capped by a face of its own, the capped
//! layout is built as solids by the same code, and each shell is then
//! moved into the void region and its caps killed, so building a solid
//! never changes.
//!
//! [`mev_reversed`]: crate::euler::mev_reversed

use crate::euler::{self, Corner};
use crate::geom::{Curve, Curve2, Point3, Surface};
use crate::name::Derive;
use crate::name::{Name, OpKey, Role};
use crate::tol::{LINEAR_RESOLUTION, Tolerance};
use crate::topo::{
    Body, Curve2Id, CurveId, EdgeId, FaceId, FinId, LoopId, Pcurve, RegionId, Sense, SurfaceId,
    VertexId,
};
use std::collections::{BTreeMap, BTreeSet};

/// A body to build. Geometry is shared by index: faces on one surface,
/// edges on one curve and fins on one pcurve name the same entry, and the
/// body gets one copy of it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Layout {
    pub(crate) surfaces: Vec<Surface>,
    pub(crate) curves: Vec<Curve>,
    pub(crate) curves2: Vec<Curve2>,
    pub(crate) vertices: Vec<Vertex>,
    pub(crate) edges: Vec<Edge>,
    pub(crate) faces: Vec<Face>,
}

#[derive(Clone, Debug)]
pub(crate) struct Vertex {
    pub(crate) point: Point3,
    pub(crate) tolerance: f64,
}

/// An edge from `start` to `end` along `curve` over `interval`
/// (increasing).
#[derive(Clone, Debug)]
pub(crate) struct Edge {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) curve: usize,
    pub(crate) interval: [f64; 2],
    pub(crate) tolerance: f64,
}

/// A face on `surface`, its normal the surface's natural one when `sense`
/// is `Forward`; its loops run counterclockwise about that normal.
#[derive(Clone, Debug)]
pub(crate) struct Face {
    pub(crate) surface: usize,
    pub(crate) sense: Sense,
    pub(crate) loops: Vec<Boundary>,
}

/// One loop of a face.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Boundary {
    /// Edges in loop order.
    Arcs(Vec<Use>),
    /// A lone vertex.
    Lone(usize),
}

/// One use of an edge by a loop: the sense the loop runs it, and its
/// pcurve on the face (a `curves2` entry and the affine map from the
/// edge's parameter to the pcurve's), if it has one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Use {
    pub(crate) edge: usize,
    pub(crate) sense: Sense,
    pub(crate) pcurve: Option<(usize, [f64; 2])>,
}

/// Why a layout couldn't be built.
/// What gathering a face's loops onto one face did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Join {
    /// Every loop is on one face.
    Done,
    /// Some moved; others can't yet.
    Moved,
    /// None could move.
    Stuck,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BuildError {
    /// An edge without exactly two uses of opposite sense, a vertex where
    /// faces meet in more than one fan, or a lone vertex that also ends
    /// edges: `faces` are those meeting there.
    NonManifold { at: Point3, faces: Vec<usize> },
    /// An Euler operator refused, or the faces didn't come out as the
    /// layout says: a layout whose loops don't bound its faces.
    Inconsistent,
}

/// The built body, and where each face, edge and vertex of the layout
/// went.
#[derive(Clone, Debug)]
pub(crate) struct Built {
    pub(crate) body: Body,
    pub(crate) faces: Vec<FaceId>,
    pub(crate) edges: BTreeMap<usize, EdgeId>,
    pub(crate) vertices: BTreeMap<usize, VertexId>,
}

/// An end of an edge at a vertex: its start or its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct End {
    ge: usize,
    start: bool,
}

/// What the builder knows before it starts: the layout checked for
/// manifoldness, with each vertex's rotation.
pub(crate) struct Plan<'a> {
    layout: &'a Layout,
    /// Each edge's two uses: face, loop, position.
    uses: BTreeMap<usize, Vec<(usize, usize, usize)>>,
    /// Each vertex's edge ends in rotation order.
    rotation: BTreeMap<usize, Vec<End>>,
    /// Lone vertices: their face.
    lone: BTreeMap<usize, usize>,
}

impl<'a> Plan<'a> {
    pub(crate) fn new(layout: &'a Layout) -> Result<Self, BuildError> {
        let mut uses: BTreeMap<usize, Vec<(usize, usize, usize)>> = BTreeMap::new();
        let mut lone: BTreeMap<usize, usize> = BTreeMap::new();
        for (k, face) in layout.faces.iter().enumerate() {
            for (l, lp) in face.loops.iter().enumerate() {
                match lp {
                    Boundary::Arcs(a) => {
                        for (i, u) in a.iter().enumerate() {
                            uses.entry(u.edge).or_default().push((k, l, i));
                        }
                    }
                    Boundary::Lone(g) => {
                        if lone.insert(*g, k).is_some() {
                            return Err(BuildError::NonManifold {
                                at: layout.vertices[*g].point,
                                faces: vec![k],
                            });
                        }
                    }
                }
            }
        }
        let arc = |k: usize, l: usize, i: usize| -> (usize, Sense) {
            match &layout.faces[k].loops[l] {
                Boundary::Arcs(a) => (a[i].edge, a[i].sense),
                Boundary::Lone(_) => unreachable!("arcs only"),
            }
        };
        for (&g, list) in &uses {
            let ok = list.len() == 2
                && arc(list[0].0, list[0].1, list[0].2).1 != arc(list[1].0, list[1].1, list[1].2).1;
            if !ok {
                let e = &layout.edges[g];
                let at = layout.curves[e.curve].point((e.interval[0] + e.interval[1]) / 2.0);
                return Err(BuildError::NonManifold {
                    at,
                    faces: list.iter().map(|u| u.0).collect(),
                });
            }
        }
        // The fans: corners at each vertex, walked in rotation order.
        let ends_of = |g: usize, s: Sense| -> (usize, End, usize, End) {
            let e = &layout.edges[g];
            match s {
                Sense::Forward => (
                    e.start,
                    End { ge: g, start: true },
                    e.end,
                    End {
                        ge: g,
                        start: false,
                    },
                ),
                Sense::Reversed => (
                    e.end,
                    End {
                        ge: g,
                        start: false,
                    },
                    e.start,
                    End { ge: g, start: true },
                ),
            }
        };
        // A corner (face, loop, i) is at the end of arc i, before arc
        // i + 1; its outgoing edge end, and the corner its twin starts.
        let mut corners: BTreeMap<usize, Vec<(usize, usize, usize)>> = BTreeMap::new();
        for (k, face) in layout.faces.iter().enumerate() {
            for (l, lp) in face.loops.iter().enumerate() {
                if let Boundary::Arcs(a) = lp {
                    for (i, u) in a.iter().enumerate() {
                        let (_, _, v, _) = ends_of(u.edge, u.sense);
                        corners.entry(v).or_default().push((k, l, i));
                    }
                }
            }
        }
        let mut rotation: BTreeMap<usize, Vec<End>> = BTreeMap::new();
        for (&v, list) in &corners {
            if lone.contains_key(&v) {
                return Err(BuildError::NonManifold {
                    at: layout.vertices[v].point,
                    faces: list.iter().map(|c| c.0).collect(),
                });
            }
            let mut seen: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
            let mut order = Vec::new();
            let mut c = list[0];
            loop {
                if !seen.insert(c) {
                    break;
                }
                let n = match &layout.faces[c.0].loops[c.1] {
                    Boundary::Arcs(a) => a.len(),
                    Boundary::Lone(_) => unreachable!(),
                };
                let (g, s) = arc(c.0, c.1, (c.2 + 1) % n);
                let (_, out_end, _, _) = ends_of(g, s);
                order.push(out_end);
                // The twin arrives along the same end: the next corner
                // follows it.
                let twin = uses[&g]
                    .iter()
                    .copied()
                    .find(|&u| (u.0, u.1, u.2) != (c.0, c.1, (c.2 + 1) % n))
                    .expect("two uses");
                c = (twin.0, twin.1, twin.2);
            }
            if seen.len() != list.len() {
                return Err(BuildError::NonManifold {
                    at: layout.vertices[v].point,
                    faces: list.iter().map(|c| c.0).collect(),
                });
            }
            rotation.insert(v, order);
        }
        Ok(Self {
            layout,
            uses,
            rotation,
            lone,
        })
    }

    /// The shells: faces joined by edges, each listed in face order.
    pub(crate) fn shells(&self) -> Vec<Vec<usize>> {
        let n = self.layout.faces.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(parent: &mut [usize], mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i];
            }
            i
        }
        for list in self.uses.values() {
            let (a, b) = (find(&mut parent, list[0].0), find(&mut parent, list[1].0));
            if a != b {
                parent[a.max(b)] = a.min(b);
            }
        }
        let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for k in 0..n {
            let r = find(&mut parent, k);
            by_root.entry(r).or_default().push(k);
        }
        by_root.into_values().collect()
    }

    /// Builds every shell: outer shells (`outer_of` `None`) as regions of
    /// their own first, then voids in their outer shells' regions. The
    /// Euler operators' names are scaffolding derived from `key` and
    /// `role`; the caller names what it built.
    pub(crate) fn build(
        &self,
        key: OpKey,
        role: Role,
        shells: &[Vec<usize>],
        outer_of: &[Option<usize>],
    ) -> Result<Built, BuildError> {
        let mut g = Grower {
            plan: self,
            body: Body::new(),
            keys: Keys {
                base: key,
                role,
                count: 0,
            },
            faces: vec![None; self.layout.faces.len()],
            edges: BTreeMap::new(),
            vertices: BTreeMap::new(),
            edge_of: BTreeMap::new(),
            vertex_of: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            curves: BTreeMap::new(),
            curves2: BTreeMap::new(),
        };
        g.body.set_recipes(false);
        let mut regions: Vec<Option<RegionId>> = vec![None; shells.len()];
        for pass in 0..2 {
            for (s, faces) in shells.iter().enumerate() {
                let void = outer_of[s].is_some();
                if (pass == 0) == void {
                    continue;
                }
                let region = outer_of[s].map(|o| regions[o].expect("outer shells first"));
                regions[s] = Some(g.shell(faces, region)?);
            }
        }
        g.finish()
    }

    fn arc(&self, k: usize, l: usize, i: usize) -> (usize, Sense) {
        match &self.layout.faces[k].loops[l] {
            Boundary::Arcs(a) => (a[i].edge, a[i].sense),
            Boundary::Lone(_) => unreachable!("arcs only"),
        }
    }
}

/// Builds `layout` as a sheet (design 295): every edge has one use (a
/// laminar edge, on a boundary) or two of opposite sense, and every
/// vertex's faces form one fan; otherwise `NonManifold`, naming the
/// layout's faces there. Each boundary, a ring of laminar uses, is capped
/// by a face of its own (on the surface of the ring's first face, with no
/// pcurves), the capped layout is built as solids through [`Plan`],
/// each shell is moved into the void ([`euler::mvsr`]) and the caps are
/// killed ([`euler::kfl`]). Shells come out in [`Plan::shells`]' order; a
/// layout with no laminar edges is built as closed sheets. The names are
/// scaffolding, as [`Plan::build`]'s are.
pub(crate) fn build_sheet(layout: &Layout, key: OpKey, role: Role) -> Result<Built, BuildError> {
    let mut uses: BTreeMap<usize, Vec<(usize, usize, usize)>> = BTreeMap::new();
    for (k, face) in layout.faces.iter().enumerate() {
        for (l, lp) in face.loops.iter().enumerate() {
            if let Boundary::Arcs(a) = lp {
                for (i, u) in a.iter().enumerate() {
                    uses.entry(u.edge).or_default().push((k, l, i));
                }
            }
        }
    }
    let arc = |(k, l, i): (usize, usize, usize)| -> Use {
        match &layout.faces[k].loops[l] {
            Boundary::Arcs(a) => a[i],
            Boundary::Lone(_) => unreachable!("arcs only"),
        }
    };
    let ends = |u: Use| -> (usize, usize) {
        let e = &layout.edges[u.edge];
        match u.sense {
            Sense::Forward => (e.start, e.end),
            Sense::Reversed => (e.end, e.start),
        }
    };
    let pinched = |v: usize, k: usize| BuildError::NonManifold {
        at: layout.vertices[v].point,
        faces: vec![k],
    };
    // Each vertex on a boundary has one laminar use leaving it and one
    // arriving; more is two sheets touching there. (Uses of two and more
    // are judged by `Plan::new` on the capped layout.)
    let mut leaving: BTreeMap<usize, (usize, usize, usize)> = BTreeMap::new();
    let mut arriving: BTreeSet<usize> = BTreeSet::new();
    for list in uses.values() {
        if let [one] = list[..] {
            let (s, e) = ends(arc(one));
            if leaving.insert(s, one).is_some() {
                return Err(pinched(s, one.0));
            }
            if !arriving.insert(e) {
                return Err(pinched(e, one.0));
            }
        }
    }
    let mut capped = layout.clone();
    let mut owner: Vec<usize> = Vec::new();
    let mut done: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
    for &first in leaving.values() {
        if done.contains(&first) {
            continue;
        }
        let mut ring = Vec::new();
        let mut at = first;
        loop {
            if !done.insert(at) {
                return Err(BuildError::Inconsistent);
            }
            ring.push(arc(at));
            let (_, v) = ends(arc(at));
            at = *leaving.get(&v).ok_or_else(|| pinched(v, at.0))?;
            if at == first {
                break;
            }
        }
        let cap = ring
            .iter()
            .rev()
            .map(|u| Use {
                edge: u.edge,
                sense: u.sense.flipped(),
                pcurve: None,
            })
            .collect();
        capped.faces.push(Face {
            surface: layout.faces[first.0].surface,
            sense: Sense::Forward,
            loops: vec![Boundary::Arcs(cap)],
        });
        owner.push(first.0);
    }
    let n = layout.faces.len();
    // A cap named in a refusal stands for the face its ring starts on.
    let own = |e: BuildError| match e {
        BuildError::NonManifold { at, faces } => BuildError::NonManifold {
            at,
            faces: faces
                .into_iter()
                .map(|k| if k < n { k } else { owner[k - n] })
                .collect(),
        },
        e => e,
    };
    let plan = Plan::new(&capped).map_err(own)?;
    let shells = plan.shells();
    let built = plan
        .build(key, role, &shells, &vec![None; shells.len()])
        .map_err(own)?;
    let mut body = built.body;
    let topo = |_: crate::Error| BuildError::Inconsistent;
    for faces in &shells {
        let shell = body.faces[built.faces[faces[0]]].shell;
        euler::mvsr(&mut body, shell).map_err(topo)?;
    }
    for &cap in &built.faces[n..] {
        euler::kfl(&mut body, cap).map_err(topo)?;
    }
    Ok(Built {
        body,
        faces: built.faces[..n].to_vec(),
        edges: built.edges,
        vertices: built.vertices,
    })
}

/// A component to grow: its vertex class, the face and loop it starts
/// from, and the face loop whose face hosts it (none for a shell's
/// first).
type Reach = (usize, usize, usize, Option<(usize, usize)>);

/// Fresh keys for the Euler operators: their names are scaffolding, but
/// must stay unique on the way.
struct Keys {
    base: OpKey,
    role: Role,
    count: u128,
}

impl Keys {
    fn next(&mut self) -> OpKey {
        self.count += 1;
        let scaffold = Name::from_u128(self.count);
        OpKey(Name::derive(self.base, self.role, &[scaffold]).to_u128())
    }
}

/// The body being grown and where everything went.
struct Grower<'p, 'a> {
    plan: &'p Plan<'a>,
    body: Body,
    keys: Keys,
    faces: Vec<Option<FaceId>>,
    edges: BTreeMap<usize, EdgeId>,
    vertices: BTreeMap<usize, VertexId>,
    /// The other way: the layout edge and vertex each built one is.
    edge_of: BTreeMap<EdgeId, usize>,
    vertex_of: BTreeMap<VertexId, usize>,
    /// Geometry added so far, by layout index, in the order first used.
    surfaces: BTreeMap<usize, SurfaceId>,
    curves: BTreeMap<usize, CurveId>,
    curves2: BTreeMap<usize, Curve2Id>,
}

impl Grower<'_, '_> {
    fn topo(e: crate::Error) -> BuildError {
        let _ = e;
        BuildError::Inconsistent
    }

    fn layout(&self) -> &Layout {
        self.plan.layout
    }

    fn surface(&mut self, k: usize) -> SurfaceId {
        let s = self.layout().faces[k].surface;
        if let Some(&id) = self.surfaces.get(&s) {
            return id;
        }
        let id = self.body.add_surface(self.layout().surfaces[s].clone());
        self.surfaces.insert(s, id);
        id
    }

    fn curve(&mut self, g: usize) -> CurveId {
        let c = self.layout().edges[g].curve;
        if let Some(&id) = self.curves.get(&c) {
            return id;
        }
        let id = self.body.add_curve(self.layout().curves[c].clone());
        self.curves.insert(c, id);
        id
    }

    fn point(&self, g: usize) -> Point3 {
        self.layout().vertices[g].point
    }

    /// The fin of a built edge running with sense `s`.
    fn fin(&self, g: usize, s: Sense) -> FinId {
        let e = self.edges[&g];
        self.body
            .edge_fins(e)
            .find(|&f| self.body.fin(f).expect("live").sense == s)
            .expect("a fin each way")
    }

    /// The corner at vertex `v` where edge end `x` goes in, from the
    /// rotation and the edge ends already built there.
    fn corner(&self, v: usize, x: End) -> Result<Corner, BuildError> {
        let built = |e: &End| self.edges.contains_key(&e.ge);
        let rot = &self.plan.rotation[&v];
        if !rot.iter().any(built) {
            let vid = self.vertices[&v];
            let l = self
                .body
                .vertex(vid)
                .expect("live")
                .lone
                .ok_or(BuildError::Inconsistent)?;
            return Ok(Corner::Lone(l));
        }
        let n = rot.len();
        let i = rot
            .iter()
            .position(|e| *e == x)
            .ok_or(BuildError::Inconsistent)?;
        let after = (1..n)
            .map(|d| rot[(i + d) % n])
            .find(built)
            .ok_or(BuildError::Inconsistent)?;
        let before = (1..n)
            .map(|d| rot[(i + n - d) % n])
            .find(built)
            .ok_or(BuildError::Inconsistent)?;
        // Leaving along `after`, after arriving along `before`.
        let f = self.fin(
            after.ge,
            if after.start {
                Sense::Forward
            } else {
                Sense::Reversed
            },
        );
        let p = self.body.fin(f).expect("live").prev;
        let want = self.fin(
            before.ge,
            if before.start {
                Sense::Reversed
            } else {
                Sense::Forward
            },
        );
        if p != want {
            return Err(BuildError::Inconsistent);
        }
        Ok(Corner::Before(f))
    }

    /// The built face holding a layout face's loop.
    fn face_of_loop(&self, k: usize, l: usize) -> FaceId {
        let lid = match &self.layout().faces[k].loops[l] {
            Boundary::Arcs(a) => {
                let f = self.fin(a[0].edge, a[0].sense);
                self.body.fin(f).expect("live").loop_
            }
            Boundary::Lone(g) => self
                .body
                .vertex(self.vertices[g])
                .expect("live")
                .lone
                .expect("lone"),
        };
        self.body.loop_(lid).expect("live").face
    }

    /// The vertices joined by a shell's edges into components, with lone
    /// vertices on their own: each vertex's component.
    fn components(&self, shell: &[usize]) -> BTreeMap<usize, usize> {
        let mut parent: BTreeMap<usize, usize> = BTreeMap::new();
        fn find(parent: &mut BTreeMap<usize, usize>, i: usize) -> usize {
            let mut r = i;
            while parent[&r] != r {
                r = parent[&r];
            }
            let mut c = i;
            while parent[&c] != r {
                let n = parent[&c];
                parent.insert(c, r);
                c = n;
            }
            r
        }
        for &k in shell {
            for lp in &self.layout().faces[k].loops {
                match lp {
                    Boundary::Lone(g) => {
                        parent.entry(*g).or_insert(*g);
                    }
                    Boundary::Arcs(a) => {
                        for u in a {
                            let e = &self.layout().edges[u.edge];
                            parent.entry(e.start).or_insert(e.start);
                            parent.entry(e.end).or_insert(e.end);
                            let (x, y) = (find(&mut parent, e.start), find(&mut parent, e.end));
                            if x != y {
                                parent.insert(x.max(y), x.min(y));
                            }
                        }
                    }
                }
            }
        }
        let keys: Vec<usize> = parent.keys().copied().collect();
        keys.into_iter()
            .map(|g| (g, find(&mut parent, g)))
            .collect()
    }

    /// Whether a face loop is one closed edge run forwards.
    fn closed_forward(&self, k: usize, l: usize) -> bool {
        match &self.layout().faces[k].loops[l] {
            Boundary::Arcs(a) => {
                let e = &self.layout().edges[a[0].edge];
                a.len() == 1 && e.start == e.end && a[0].sense == Sense::Forward
            }
            Boundary::Lone(_) => false,
        }
    }

    /// The layout face a built loop belongs to.
    fn owner(&self, l: LoopId) -> Option<usize> {
        let lp = self.body.loop_(l)?;
        if let Some(v) = lp.vertex {
            let g = self.vertex_of.get(&v)?;
            return self.plan.lone.get(g).copied();
        }
        let f = lp.first_fin?;
        let fin = self.body.fin(f)?;
        let g = *self.edge_of.get(&fin.edge)?;
        self.plan.uses[&g]
            .iter()
            .find(|u| self.plan.arc(u.0, u.1, u.2).1 == fin.sense)
            .map(|u| u.0)
    }

    /// After a component hosted in the face of face `k`'s loop `a` from
    /// its loop `l`: if MEF left loop `l` on a face of its own (a closed
    /// edge run forwards), that face joins the host by KFMRH, and the loops
    /// of other faces on the host leave it again by MFKRH.
    fn settle(&mut self, k: usize, a: usize, l: usize) -> Result<(), BuildError> {
        let host = self.face_of_loop(k, a);
        let mine = self.face_of_loop(k, l);
        if host == mine {
            return Ok(());
        }
        if self.body.face_loops(mine).count() != 1 {
            return Err(BuildError::Inconsistent);
        }
        euler::kfmrh(&mut self.body, self.keys.next(), host, mine).map_err(Self::topo)?;
        let foreign: Vec<LoopId> = self
            .body
            .face_loops(host)
            .filter(|&x| self.owner(x) != Some(k))
            .collect();
        if foreign.len() > 1 {
            return Err(BuildError::Inconsistent);
        }
        for x in foreign {
            euler::mfkrh(&mut self.body, self.keys.next(), x).map_err(Self::topo)?;
        }
        Ok(())
    }

    /// Gathers face `k`'s loops onto one face: the face holding the most
    /// of them, or with `any_keep` each other holder in turn when that one
    /// can take none. Each other holder gives up its loops but one, each
    /// as a face of its own (MFKRH), and every such face joins by KFMRH.
    /// `Moved` or `Stuck` when a holder can't give up a loop yet: moving
    /// it would split the shell.
    fn join_loops(&mut self, k: usize, any_keep: bool) -> Result<Join, BuildError> {
        let n = self.layout().faces[k].loops.len();
        let holders: Vec<FaceId> = (0..n).map(|l| self.face_of_loop(k, l)).collect();
        let count = |f: FaceId| holders.iter().filter(|&&h| h == f).count();
        // The most loops first, then the lowest face.
        let mut keeps = holders.clone();
        keeps.sort_by_key(|&f| (core::cmp::Reverse(count(f)), f));
        keeps.dedup();
        let tries = if any_keep { keeps.len() } else { 1 };
        for &keep in &keeps[..tries] {
            let (done, moved) = self.gather(&holders, keep)?;
            if done {
                self.faces[k] = Some(keep);
                return Ok(Join::Done);
            }
            if moved {
                return Ok(Join::Moved);
            }
        }
        Ok(Join::Stuck)
    }

    /// Moves the loops `holders` hold onto `keep`: whether all are there
    /// now, and whether any moved.
    fn gather(&mut self, holders: &[FaceId], keep: FaceId) -> Result<(bool, bool), BuildError> {
        let (mut done, mut moved) = (true, false);
        for &f in holders {
            if f == keep || self.body.face(f).is_none() {
                continue;
            }
            let others: Vec<LoopId> = self.body.face_loops(f).collect();
            for &x in &others {
                if self.body.face_loops(f).count() == 1 {
                    break;
                }
                match euler::mfkrh(&mut self.body, self.keys.next(), x) {
                    Ok((m, _)) => {
                        euler::kfmrh(&mut self.body, self.keys.next(), keep, m.face)
                            .map_err(Self::topo)?;
                        moved = true;
                    }
                    Err(crate::Error::Topology(crate::TopologyError::WouldDisconnect)) => {}
                    Err(e) => return Err(Self::topo(e)),
                }
            }
            if self.body.face_loops(f).count() == 1 {
                euler::kfmrh(&mut self.body, self.keys.next(), keep, f).map_err(Self::topo)?;
                moved = true;
            } else {
                done = false;
            }
        }
        Ok((done, moved))
    }

    /// The loop's starting vertex.
    fn loop_start(&self, k: usize, l: usize) -> usize {
        match &self.layout().faces[k].loops[l] {
            Boundary::Lone(g) => *g,
            Boundary::Arcs(a) => {
                let e = &self.layout().edges[a[0].edge];
                if a[0].sense == Sense::Forward {
                    e.start
                } else {
                    e.end
                }
            }
        }
    }

    /// Grows one shell; returns its region.
    fn shell(&mut self, shell: &[usize], region: Option<RegionId>) -> Result<RegionId, BuildError> {
        let comp = self.components(shell);
        // Loopless faces: a whole sphere or torus.
        if shell.len() == 1 && self.layout().faces[shell[0]].loops.is_empty() {
            let k = shell[0];
            let s = self.surface(k);
            let p = self.layout().surfaces[self.layout().faces[k].surface].point(0.0, 0.0);
            let (r, face, lp) = match region {
                None => {
                    let m = euler::mvfs(&mut self.body, self.keys.next(), p, s)
                        .map_err(Self::topo)?
                        .0;
                    (m.region, m.face, m.loop_)
                }
                Some(r) => {
                    let m = euler::mvs(&mut self.body, self.keys.next(), r, p, s)
                        .map_err(Self::topo)?
                        .0;
                    (r, m.face, m.loop_)
                }
            };
            euler::kvr(&mut self.body, lp).map_err(Self::topo)?;
            self.faces[k] = Some(face);
            return Ok(r);
        }
        // Components in the order faces reach them, each with the face
        // loop it starts from.
        // Each face loop's component, as a dense index.
        let mut index: BTreeMap<usize, usize> = BTreeMap::new();
        let mut roots: Vec<usize> = Vec::new();
        let of: Vec<Vec<usize>> = shell
            .iter()
            .map(|&k| {
                (0..self.layout().faces[k].loops.len())
                    .map(|l| {
                        let c = comp[&self.loop_start(k, l)];
                        *index.entry(c).or_insert_with(|| {
                            roots.push(c);
                            roots.len() - 1
                        })
                    })
                    .collect()
            })
            .collect();
        let mut done = vec![false; roots.len()];
        let mut order: Vec<Reach> = Vec::new();
        let first = (shell[0], 0usize);
        order.push((roots[of[0][0]], first.0, first.1, None));
        done[of[0][0]] = true;
        loop {
            // Every way to reach a new component: a face with a loop in a
            // built component and one in the new one.
            let mut ways: Vec<(usize, usize, usize, usize)> = Vec::new();
            for (i, &k) in shell.iter().enumerate() {
                let Some(a) = of[i].iter().position(|&c| done[c]) else {
                    continue;
                };
                for (l, &c) in of[i].iter().enumerate() {
                    if !done[c] {
                        ways.push((c, k, l, a));
                    }
                }
            }
            if ways.is_empty() {
                break;
            }
            // Prefer a loop that doesn't start on a closed edge it runs
            // forwards: MEF leaves that one off the host face.
            let c = ways[0].0;
            let pick = ways
                .iter()
                .filter(|w| w.0 == c)
                .find(|w| !self.closed_forward(w.1, w.2))
                .or_else(|| ways.iter().find(|w| w.0 == c))
                .copied()
                .expect("a way");
            done[c] = true;
            order.push((roots[c], pick.1, pick.2, Some((pick.1, pick.3))));
        }
        let mut region_out = region;
        for (c, k, l, host) in order {
            let r = self.component(shell, &comp, c, (k, l), host, region_out)?;
            region_out.get_or_insert(r);
            if let Some((hk, ha)) = host {
                self.settle(hk, ha, l)?;
            }
        }
        // Loops of one face left on separate faces join the face holding
        // the most of them (KFMRH takes faces with one loop). A face that
        // can't give up a loop yet (MFKRH would split the shell while
        // another face's loops are still apart) waits for the others.
        // When none can, each face's other holders are tried as the one
        // that keeps its loops (issue #285: two faces each holding only
        // that face's loops, neither able to give one up to the other the
        // build order made the keeper), a round at a time until every
        // face is gathered or a round moves nothing.
        let mut pending: Vec<usize> = shell.to_vec();
        let mut rounds = 0usize;
        while !pending.is_empty() {
            let before = pending.len();
            let mut left = Vec::new();
            for k in pending {
                if self.join_loops(k, false)? != Join::Done {
                    left.push(k);
                }
            }
            if left.len() == before {
                let (mut moved, mut still) = (false, Vec::new());
                for k in left {
                    match self.join_loops(k, true)? {
                        Join::Done => moved = true,
                        Join::Moved => {
                            moved = true;
                            still.push(k);
                        }
                        Join::Stuck => still.push(k),
                    }
                }
                rounds += 1;
                if !moved || rounds > shell.len() * shell.len() {
                    return Err(BuildError::Inconsistent);
                }
                left = still;
            }
            pending = left;
        }
        let mut used: BTreeSet<FaceId> = BTreeSet::new();
        for &k in shell {
            if !used.insert(self.faces[k].expect("built")) {
                return Err(BuildError::Inconsistent);
            }
        }
        region_out.ok_or(BuildError::Inconsistent)
    }

    /// Grows one component of a shell's edge graph, from the start of
    /// face loop `start`, inside the face holding face loop `host` (or as
    /// a new shell). Returns the shell's region.
    fn component(
        &mut self,
        shell: &[usize],
        comp: &BTreeMap<usize, usize>,
        c: usize,
        start: (usize, usize),
        host: Option<(usize, usize)>,
        region: Option<RegionId>,
    ) -> Result<RegionId, BuildError> {
        let root = self.loop_start(start.0, start.1);
        let p = self.point(root);
        let mut out_region = region;
        match host {
            None => {
                let s = self.surface(start.0);
                let (r, v) = match region {
                    None => {
                        let m = euler::mvfs(&mut self.body, self.keys.next(), p, s)
                            .map_err(Self::topo)?
                            .0;
                        (m.region, m.vertex)
                    }
                    Some(r) => {
                        let m = euler::mvs(&mut self.body, self.keys.next(), r, p, s)
                            .map_err(Self::topo)?
                            .0;
                        (r, m.vertex)
                    }
                };
                out_region = Some(r);
                self.vertices.insert(root, v);
                self.vertex_of.insert(v, root);
            }
            Some((k, l)) => {
                let f = self.face_of_loop(k, l);
                let m = euler::mvr(&mut self.body, self.keys.next(), f, p)
                    .map_err(Self::topo)?
                    .0;
                self.vertices.insert(root, m.vertex);
                self.vertex_of.insert(m.vertex, root);
            }
        }
        // The component's edges, the start loop's first arc first.
        let mut ges: Vec<usize> = Vec::new();
        for &k in shell {
            for lp in &self.layout().faces[k].loops {
                if let Boundary::Arcs(a) = lp {
                    for u in a {
                        let g = u.edge;
                        if comp[&self.layout().edges[g].start] == c && !ges.contains(&g) {
                            ges.push(g);
                        }
                    }
                }
            }
        }
        ges.sort_unstable();
        if let Boundary::Arcs(a) = &self.layout().faces[start.0].loops[start.1] {
            let g0 = a[0].edge;
            ges.retain(|&g| g != g0);
            ges.insert(0, g0);
        }
        // A spanning tree, breadth first from the root, each vertex's edges
        // in the order above.
        let mut around: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &g in &ges {
            let e = &self.layout().edges[g];
            if e.start != e.end {
                around.entry(e.start).or_default().push(g);
                around.entry(e.end).or_default().push(g);
            }
        }
        let mut tree: BTreeSet<usize> = BTreeSet::new();
        let mut reached: BTreeSet<usize> = BTreeSet::from([root]);
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(u) = queue.pop_front() {
            for &g in around.get(&u).map_or(&[][..], |v| &v[..]) {
                let (es, ee, interval) = {
                    let e = &self.layout().edges[g];
                    (e.start, e.end, e.interval)
                };
                let w = if es == u { ee } else { es };
                if reached.contains(&w) {
                    continue;
                }
                let has_s = es == u;
                let at = self.corner(
                    u,
                    End {
                        ge: g,
                        start: has_s,
                    },
                )?;
                let curve = self.curve(g);
                let pw = self.point(w);
                let key = self.keys.next();
                let m = if has_s {
                    euler::mev(&mut self.body, key, at, pw, curve, interval)
                } else {
                    euler::mev_reversed(&mut self.body, key, at, pw, curve, interval)
                }
                .map_err(Self::topo)?
                .0;
                self.edges.insert(g, m.edge);
                self.edge_of.insert(m.edge, g);
                self.vertices.insert(w, m.vertex);
                self.vertex_of.insert(m.vertex, w);
                reached.insert(w);
                tree.insert(g);
                queue.push_back(w);
            }
        }
        // Every other edge closes a face, joins two loops, or makes a
        // handle.
        for &g in &ges {
            if tree.contains(&g) {
                continue;
            }
            let (es, ee, interval) = {
                let e = &self.layout().edges[g];
                (e.start, e.end, e.interval)
            };
            let from = self.corner(es, End { ge: g, start: true })?;
            let to = self.corner(
                ee,
                End {
                    ge: g,
                    start: false,
                },
            )?;
            if es == ee && from == to {
                // A closed edge between the same two ends: MEF puts its end
                // before its start in the rotation.
                let (out, back) = (
                    End { ge: g, start: true },
                    End {
                        ge: g,
                        start: false,
                    },
                );
                // Whether the end comes just before the start, or just
                // after; neither where other ends lie between both ways.
                let normal = |rot: &[End]| {
                    let at = |x: End| rot.iter().position(|y| *y == x);
                    let (s, e) = (at(out)?, at(back)?);
                    let n = rot.len();
                    ((e + 1) % n == s)
                        .then_some(true)
                        .or(((s + 1) % n == e).then_some(false))
                };
                let rot = &self.plan.rotation[&es];
                // Edges not placed yet don't count: of two closed edges
                // touching at the vertex, one is placed with the other's
                // ends still to come between its own (#2505).
                let placed = || -> Vec<End> {
                    let there = |x: &&End| x.ge == g || self.edges.contains_key(&x.ge);
                    rot.iter().filter(there).copied().collect()
                };
                let normal = matches!(from, Corner::Lone(_))
                    || normal(rot)
                        .or_else(|| normal(&placed()))
                        .ok_or(BuildError::Inconsistent)?;
                if !normal {
                    // Its start just before its end (issue #323): the
                    // edge's own face lies against it.
                    let curve = self.curve(g);
                    let made = euler::mef_closed_reversed(
                        &mut self.body,
                        self.keys.next(),
                        from,
                        curve,
                        interval,
                    )
                    .map_err(Self::topo)?
                    .0
                    .edge;
                    self.edges.insert(g, made);
                    self.edge_of.insert(made, g);
                    continue;
                }
            }
            let curve = self.curve(g);
            let (la, lb) = (self.corner_loop(from), self.corner_loop(to));
            let made = if la == lb {
                euler::mef(&mut self.body, self.keys.next(), from, to, curve, interval)
                    .map_err(Self::topo)?
                    .0
                    .edge
            } else {
                let (fa, fb) = (
                    self.body.loop_(la).expect("live").face,
                    self.body.loop_(lb).expect("live").face,
                );
                if fa != fb {
                    let one = |f: FaceId| self.body.face_loops(f).count() == 1;
                    let (keep, kill) = if one(fb) {
                        (fa, fb)
                    } else if one(fa) {
                        (fb, fa)
                    } else {
                        return Err(BuildError::Inconsistent);
                    };
                    euler::kfmrh(&mut self.body, self.keys.next(), keep, kill)
                        .map_err(Self::topo)?;
                }
                euler::mekr(&mut self.body, self.keys.next(), from, to, curve, interval)
                    .map_err(Self::topo)?
                    .0
                    .edge
            };
            self.edges.insert(g, made);
            self.edge_of.insert(made, g);
        }
        out_region.ok_or(BuildError::Inconsistent)
    }

    fn corner_loop(&self, c: Corner) -> LoopId {
        match c {
            Corner::Before(f) => self.body.fin(f).expect("live").loop_,
            Corner::Lone(l) => l,
        }
    }

    /// Surfaces, pcurves and tolerances, once every shell is grown.
    fn finish(mut self) -> Result<Built, BuildError> {
        let layout = self.plan.layout;
        for k in 0..layout.faces.len() {
            let face = self.faces[k].ok_or(BuildError::Inconsistent)?;
            let s = self.surface(k);
            euler::set_surface(&mut self.body, face, s, layout.faces[k].sense)
                .map_err(Self::topo)?;
            for lp in &layout.faces[k].loops {
                if let Boundary::Arcs(a) = lp {
                    for u in a {
                        let Some((c, map)) = u.pcurve else {
                            continue;
                        };
                        let fin = self.fin(u.edge, u.sense);
                        let id = match self.curves2.get(&c) {
                            Some(&id) => id,
                            None => {
                                let id = self.body.add_curve2(layout.curves2[c].clone());
                                self.curves2.insert(c, id);
                                id
                            }
                        };
                        euler::set_pcurve(&mut self.body, fin, Some(Pcurve { curve: id, map }))
                            .map_err(Self::topo)?;
                    }
                }
            }
        }
        let tol =
            |t: f64| Tolerance::new(t.max(LINEAR_RESOLUTION)).map_err(|_| BuildError::Inconsistent);
        let mut vertex_tol: BTreeMap<usize, f64> = BTreeMap::new();
        for (&g, &e) in &self.edges {
            let le = &layout.edges[g];
            let curve = &layout.curves[le.curve];
            // The edge's curve may end a little way from its vertex: both
            // tolerances cover the gap.
            let mut t_edge = le.tolerance;
            for (t, v) in [(le.interval[0], le.start), (le.interval[1], le.end)] {
                let d = curve.point(t).distance(layout.vertices[v].point) * 1.0001 + 1e-12;
                t_edge = t_edge.max(d);
                let x = vertex_tol.entry(v).or_insert(0.0);
                *x = x.max(d);
            }
            euler::set_edge_tolerance(&mut self.body, e, tol(t_edge)?).map_err(Self::topo)?;
        }
        for (&g, &v) in &self.vertices {
            let t = layout.vertices[g]
                .tolerance
                .max(vertex_tol.get(&g).copied().unwrap_or(0.0));
            euler::set_vertex_tolerance(&mut self.body, v, tol(t)?).map_err(Self::topo)?;
        }
        Ok(Built {
            body: self.body,
            faces: self.faces.into_iter().map(|f| f.expect("built")).collect(),
            edges: self.edges,
            vertices: self.vertices,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Frame, Line, Plane};
    use crate::topo::BodyKind;

    /// Planar faces in `z = 0` from points and vertex cycles
    /// (counterclockwise seen from +z), every edge a line, no pcurves.
    fn flat(points: &[(f64, f64)], faces: &[&[usize]]) -> Layout {
        let mut out = Layout {
            surfaces: vec![Surface::Plane(Plane::new(Frame::WORLD))],
            vertices: points
                .iter()
                .map(|&(x, y)| Vertex {
                    point: Point3::new(x, y, 0.0),
                    tolerance: LINEAR_RESOLUTION,
                })
                .collect(),
            ..Layout::default()
        };
        let mut edge_of: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for cycle in faces {
            let n = cycle.len();
            let mut uses = Vec::new();
            for k in 0..n {
                let (a, b) = (cycle[k], cycle[(k + 1) % n]);
                let (lo, hi) = (a.min(b), a.max(b));
                let g = match edge_of.get(&(lo, hi)) {
                    Some(&g) => g,
                    None => {
                        let (p, q) = (out.vertices[lo].point, out.vertices[hi].point);
                        out.curves.push(Curve::Line(Line::through(p, q).unwrap()));
                        out.edges.push(Edge {
                            start: lo,
                            end: hi,
                            curve: out.curves.len() - 1,
                            interval: [0.0, p.distance(q)],
                            tolerance: LINEAR_RESOLUTION,
                        });
                        edge_of.insert((lo, hi), out.edges.len() - 1);
                        out.edges.len() - 1
                    }
                };
                let sense = if a < b {
                    Sense::Forward
                } else {
                    Sense::Reversed
                };
                uses.push(Use {
                    edge: g,
                    sense,
                    pcurve: None,
                });
            }
            out.faces.push(Face {
                surface: 0,
                sense: Sense::Forward,
                loops: vec![Boundary::Arcs(uses)],
            });
        }
        out
    }

    #[test]
    fn a_square_builds_as_a_sheet() {
        let l = flat(
            &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
            &[&[0, 1, 2, 3]],
        );
        let built = build_sheet(&l, OpKey(1), Role::NewFace).unwrap();
        let mut b = built.body;
        assert_eq!(b.kind(), BodyKind::Sheet);
        assert_eq!(crate::check::check_topology(&b), []);
        assert_eq!(
            (b.faces().count(), b.edges().count(), b.vertices().count()),
            (1, 4, 4)
        );
        assert!(b.edges().all(|e| b.is_laminar(e)));
        assert_eq!(
            (built.faces.len(), built.edges.len(), built.vertices.len()),
            (1, 4, 4)
        );
        crate::pcurve::fill(&mut b).unwrap();
        assert_eq!(crate::check::check(&b), []);
    }

    #[test]
    fn two_squares_share_an_inner_edge() {
        let l = flat(
            &[
                (0.0, 0.0),
                (1.0, 0.0),
                (2.0, 0.0),
                (2.0, 1.0),
                (1.0, 1.0),
                (0.0, 1.0),
            ],
            &[&[0, 1, 4, 5], &[1, 2, 3, 4]],
        );
        let mut b = build_sheet(&l, OpKey(2), Role::NewFace).unwrap().body;
        assert_eq!((b.faces().count(), b.edges().count()), (2, 7));
        assert_eq!(b.edges().filter(|&e| b.is_laminar(e)).count(), 6);
        crate::pcurve::fill(&mut b).unwrap();
        assert_eq!(crate::check::check(&b), []);
    }

    #[test]
    fn triangles_touching_at_a_corner_are_refused() {
        let l = flat(
            &[
                (0.0, 0.0),
                (1.0, -0.5),
                (1.0, 0.5),
                (-1.0, 0.5),
                (-1.0, -0.5),
            ],
            &[&[0, 1, 2], &[0, 3, 4]],
        );
        match build_sheet(&l, OpKey(3), Role::NewFace) {
            Err(BuildError::NonManifold { at, .. }) => assert_eq!(at, Point3::ORIGIN),
            other => panic!("{:?}", other.map(|b| b.body.counts())),
        }
    }

    /// Issue #323: a closed edge whose two ends lie side by side at a
    /// vertex, start first, between edges already built. A disc whose
    /// circle starts at a reflex corner of the sheet around it, the circle
    /// running each way round.
    #[test]
    fn a_closed_edge_starting_just_before_its_end_builds() {
        use crate::geom::{Circle, Vector3};
        for z in [1.0, -1.0] {
            let mut l = flat(
                &[
                    (0.0, 0.0),
                    (3.0, -1.0),
                    (3.0, 3.0),
                    (-3.0, 3.0),
                    (-3.0, -1.0),
                ],
                &[&[0, 1, 2, 3, 4]],
            );
            let frame = Frame::new(
                Point3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, z),
                Vector3::new(0.0, -1.0, 0.0),
            )
            .unwrap();
            l.curves
                .push(Curve::Circle(Circle::new(frame, 1.0).unwrap()));
            l.edges.push(Edge {
                start: 0,
                end: 0,
                curve: l.curves.len() - 1,
                interval: [0.0, core::f64::consts::TAU],
                tolerance: LINEAR_RESOLUTION,
            });
            let g = l.edges.len() - 1;
            let (disc, hole) = if z > 0.0 {
                (Sense::Forward, Sense::Reversed)
            } else {
                (Sense::Reversed, Sense::Forward)
            };
            let Boundary::Arcs(outer) = &mut l.faces[0].loops[0] else {
                unreachable!()
            };
            outer.push(Use {
                edge: g,
                sense: hole,
                pcurve: None,
            });
            l.faces.push(Face {
                surface: 0,
                sense: Sense::Forward,
                loops: vec![Boundary::Arcs(vec![Use {
                    edge: g,
                    sense: disc,
                    pcurve: None,
                }])],
            });
            let built = build_sheet(&l, OpKey(4), Role::NewFace).unwrap();
            let mut b = built.body;
            assert_eq!(crate::check::check_topology(&b), [], "z = {z}");
            assert_eq!((b.faces().count(), b.edges().count()), (2, 6));
            crate::pcurve::fill(&mut b).unwrap();
            assert_eq!(crate::check::check(&b), [], "z = {z}");
        }
    }
}
