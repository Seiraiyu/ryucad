//! Names and the journal: what the result's faces, edges and vertices
//! are called, and what happened to every operand's.
//!
//! Each operand entity has an operand name: a target entity its own; a
//! tool entity `(key, Placed, [tool, own])`, `tool` being
//! `(key, Tool, [the tool's key])`, so copies of one body placed as
//! several tools never collide and moving a tool renames nothing. Then:
//!
//! - a face kept whole (perhaps trimmed, with new holes) keeps its operand
//!   name; a face split into several kept pieces names each
//!   `(key, Piece, [face, cutters...])`, the cutters being the sorted
//!   names of the other operands' faces whose curves bound the piece;
//! - an edge kept whole keeps its operand name; one cut into several kept
//!   pieces names each `(key, Cut, [edge, cutters...])`, the cutters being
//!   the faces of other operands at its two ends, sorted;
//! - an edge where two faces meet is `(key, IntersectionEdge, [a, b])`,
//!   the target's or the lower tool's face first;
//! - a vertex an operand had keeps its operand name; any other is
//!   `(key, IntersectionVertex, [faces...])`, the faces meeting there,
//!   sorted;
//! - faces and edges merged afterwards are `(key, Merged, [names...])`,
//!   the merged names sorted, except that an operand face or edge split
//!   into pieces that are all kept and merged back into one is whole
//!   again, and keeps its operand name (a tool touching a face flush
//!   from outside leaves it as it was).
//!
//! Names that would still collide get an ordinal, counted in the order
//! the pieces or edges were made, as a last parent. Names depend on the
//! caller's keys and on which faces cut which, never on coordinates.
//!
//! The journal records `Placed` for every tool entity, `Split` for each
//! entity split into several, `Merged` for every merge, `Created` for
//! intersection edges and vertices, `Modified` for entities kept whole
//! whose boundary or geometry changed, and `Deleted` for entities that
//! didn't survive.

use super::FaceRef;
use super::build::Kept;
use super::merge::Sources;
use super::table::{Boundary, GeId, GvId, Member, Table};
use crate::name::{BooleanRole, Event, Journal, Name, OpKey, Role, ToolKey};
use crate::split::Piece;
use crate::topo::{Body, EdgeId, EntityId, FaceId, VertexId};
use std::collections::{BTreeMap, BTreeSet};

/// One side of a division (plan 12.D), named as part of the whole: the
/// side's role (`Front` or `Back`), and what every side kept, so a face
/// or an edge the tools cut between the sides is split on each, and a
/// tool's entities used on both sides have a name on each.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sides<'a> {
    pub(crate) role: BooleanRole,
    /// Every side's kept pieces.
    pub(crate) kept: &'a [Kept],
    /// Every global edge a side's result is made of.
    pub(crate) edges: &'a BTreeSet<GeId>,
}

/// Names every face, edge and vertex of `body` and returns the journal:
/// `pieces` are every operand face's pieces, `kept` those the result kept.
/// With `sides`, `body` is one side of a division: tool entities are
/// placed under the side's tool name, and faces and edges count as split
/// when any side holds another piece of them. Its journal speaks for
/// this side alone; [`combine`] makes one of the sides'.
#[allow(clippy::too_many_arguments)]
pub(crate) fn name(
    key: OpKey,
    ops: &[Body],
    tools: &[ToolKey],
    table: &Table,
    (pieces, kept): (&[Piece], &[Kept]),
    body: &mut Body,
    sources: &Sources,
    sides: Option<Sides>,
) -> Journal {
    let mut journal = Journal::new();
    body.set_recipes(true);
    // Operand names.
    let tool_names: Vec<Name> = tools
        .iter()
        .map(|t| {
            let n = body.derive_name(
                "boolean",
                key,
                Role::Boolean(BooleanRole::Tool),
                &[Name::from_u128(t.0)],
            );
            match sides {
                Some(sd) => body.derive_name("boolean", key, Role::Boolean(sd.role), &[n]),
                None => n,
            }
        })
        .collect();
    let mut placed: BTreeMap<(usize, EntityId), Name> = BTreeMap::new();
    for (op, b) in ops.iter().enumerate() {
        let entities = b
            .faces()
            .map(EntityId::Face)
            .chain(b.edges().map(EntityId::Edge))
            .chain(b.vertices().map(EntityId::Vertex));
        for x in entities {
            let own = b.name_of(x).expect("live");
            let n = if op == 0 {
                own
            } else {
                let to = body.derive_name(
                    "boolean",
                    key,
                    Role::Boolean(BooleanRole::Placed),
                    &[tool_names[op - 1], own],
                );
                journal.push(Event::Placed {
                    tool: tools[op - 1],
                    from: own,
                    to,
                });
                to
            };
            placed.insert((op, x), n);
        }
    }
    let face_name = |f: FaceRef| placed[&(f.op, EntityId::Face(f.face))];
    // Kept pieces per operand face.
    let mut pieces_of: BTreeMap<FaceRef, Vec<usize>> = BTreeMap::new();
    for (k, kf) in kept.iter().enumerate() {
        pieces_of.entry(kf.piece.face).or_default().push(k);
    }
    // How many pieces of each operand face every side keeps.
    let mut count_of: BTreeMap<FaceRef, usize> = BTreeMap::new();
    for k in sides.map_or(kept, |sd| sd.kept) {
        *count_of.entry(k.piece.face).or_default() += 1;
    }
    // Operand faces split and merged back whole: every piece kept, and
    // all of them, and nothing else, in one result face.
    let mut split_into: BTreeMap<FaceRef, usize> = BTreeMap::new();
    for p in pieces {
        *split_into.entry(p.face).or_default() += 1;
    }
    let whole: BTreeSet<FaceRef> = sources
        .faces
        .values()
        .filter_map(|ks| {
            let f = kept[ks[0]].piece.face;
            (ks.len() > 1
                && ks.iter().all(|&k| kept[k].piece.face == f)
                && ks.len() == split_into[&f]
                && pieces_of[&f].len() == ks.len())
            .then_some(f)
        })
        .collect();
    // Each kept piece's name.
    let mut piece_name: Vec<Name> = vec![Name::from_u128(0); kept.len()];
    let mut parents_seen: BTreeMap<Vec<Name>, usize> = BTreeMap::new();
    let mut zz: Vec<(char, Vec<Name>, Name, String, String, String)> = Vec::new();
    let zk = Zz { ops, table, kept, face_name: &face_name };
    for (f, list) in &pieces_of {
        if whole.contains(f) {
            for &k in list {
                piece_name[k] = face_name(*f);
            }
            continue;
        }
        if count_of[f] == 1 {
            piece_name[list[0]] = face_name(*f);
            continue;
        }
        for &k in list {
            let mut cutters: BTreeSet<Name> = BTreeSet::new();
            for lp in &kept[k].piece.loops {
                if let Boundary::Arcs(a) = lp {
                    for &(g, _) in a {
                        for c in cutters_of(ops, table, g, *f) {
                            cutters.insert(face_name(c));
                        }
                    }
                }
            }
            let mut parents = vec![face_name(*f)];
            let cut = 1..1 + cutters.len();
            parents.extend(cutters);
            let zb = parents.clone();
            let ordinal = parents_seen.entry(parents.clone()).or_insert(0);
            if *ordinal > 0 {
                parents.push(Name::from_u128(*ordinal as u128));
            }
            *ordinal += 1;
            piece_name[k] = body.derive_name_sorted(
                "boolean",
                key,
                Role::Boolean(BooleanRole::Piece),
                &parents,
                cut,
            );
            zz.push(('p', zb, piece_name[k], String::new(), zk.piece(k), zk.piece2(k)));
        }
    }
    // Faces.
    let mut result_faces: BTreeSet<Name> = BTreeSet::new();
    let faces: Vec<(FaceId, Vec<usize>)> =
        sources.faces.iter().map(|(f, v)| (*f, v.clone())).collect();
    for (f, ks) in &faces {
        let n = if ks.len() == 1 || whole.contains(&kept[ks[0]].piece.face) {
            piece_name[ks[0]]
        } else {
            let mut ps: Vec<Name> = ks.iter().map(|&k| piece_name[k]).collect();
            ps.sort();
            ps.dedup();
            let child = body.derive_name_sorted(
                "boolean",
                key,
                Role::Boolean(BooleanRole::Merged),
                &ps,
                0..ps.len(),
            );
            journal.push(Event::merged_all(ps, child));
            child
        };
        body.rename(EntityId::Face(*f), n);
        result_faces.insert(n);
    }
    // What happened to each operand face.
    for (op, b) in ops.iter().enumerate() {
        for face in b.faces() {
            let r = FaceRef { op, face };
            let n = face_name(r);
            match pieces_of.get(&r).map(Vec::len) {
                None | Some(0) => journal.push(Event::Deleted(n)),
                Some(_) if whole.contains(&r) => {
                    if kept[pieces_of[&r][0]].reversed {
                        journal.push(Event::Modified(n));
                    }
                }
                Some(1) if count_of[&r] == 1 => {
                    let k = pieces_of[&r][0];
                    let changed = kept[k].reversed || kept[k].piece.loops != table.faces[&r].loops;
                    if changed && result_faces.contains(&n) {
                        journal.push(Event::Modified(n));
                    }
                }
                Some(_) => {
                    let mut children: Vec<Name> =
                        pieces_of[&r].iter().map(|&k| piece_name[k]).collect();
                    children.sort();
                    journal.push(Event::Split {
                        parent: n,
                        children,
                    });
                }
            }
        }
    }
    // Edges: each kept global edge's name, then merges.
    let used: BTreeSet<GeId> = sources.edges.values().flatten().copied().collect();
    let mut kept_of_edge: BTreeMap<(usize, EdgeId), Vec<GeId>> = BTreeMap::new();
    for &g in &used {
        if let Member::Edge(e) = table.edges[g].members[0] {
            kept_of_edge.entry((e.op, e.edge)).or_default().push(g);
        }
    }
    // How many pieces of each operand edge every side keeps.
    let mut edge_count: BTreeMap<(usize, EdgeId), usize> = BTreeMap::new();
    for &g in sides.map_or(&used, |sd| sd.edges) {
        if let Member::Edge(e) = table.edges[g].members[0] {
            *edge_count.entry((e.op, e.edge)).or_default() += 1;
        }
    }
    // Operand edges cut and merged back whole, likewise.
    let mut cut_into: BTreeMap<(usize, EdgeId), BTreeSet<GeId>> = BTreeMap::new();
    for (g, ge) in table.edges.iter().enumerate() {
        if let Member::Edge(e) = ge.members[0] {
            cut_into.entry((e.op, e.edge)).or_default().insert(g);
        }
    }
    let whole_edge = |gs: &[GeId]| -> Option<(usize, EdgeId)> {
        let Member::Edge(e) = table.edges[gs[0]].members[0] else {
            return None;
        };
        let all = &cut_into[&(e.op, e.edge)];
        (gs.len() > 1 && gs.len() == all.len() && gs.iter().all(|g| all.contains(g)))
            .then_some((e.op, e.edge))
    };
    let rejoined: BTreeSet<(usize, EdgeId)> = sources
        .edges
        .values()
        .filter_map(|gs| whole_edge(gs))
        .collect();
    let mut ge_name: BTreeMap<GeId, Name> = BTreeMap::new();
    let mut by_pair: BTreeMap<(FaceRef, FaceRef), usize> = BTreeMap::new();
    let mut by_cut: BTreeMap<Vec<Name>, usize> = BTreeMap::new();
    for &g in &used {
        let ge = &table.edges[g];
        let n = match ge.members[0] {
            Member::Edge(e) => {
                let own = placed[&(e.op, EntityId::Edge(e.edge))];
                if edge_count[&(e.op, e.edge)] == 1 || rejoined.contains(&(e.op, e.edge)) {
                    own
                } else {
                    let mut cutters: BTreeSet<Name> = BTreeSet::new();
                    // In one body (a self-union) the cutters are the
                    // faces the edge doesn't bound.
                    let bounds: Vec<FaceRef> = if table.one {
                        let b = &ops[e.op];
                        b.edge_fins(e.edge)
                            .map(|fin| FaceRef {
                                op: e.op,
                                face: b.loops[b.fins[fin].loop_].face,
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    for v in [ge.start, ge.end] {
                        for c in &table.vertices[v].faces {
                            let other = if table.one {
                                !bounds.contains(c)
                            } else {
                                c.op != e.op
                            };
                            if other {
                                cutters.insert(face_name(*c));
                            }
                        }
                    }
                    let mut parents = vec![own];
                    let cut = 1..1 + cutters.len();
                    parents.extend(cutters);
                    let zb = parents.clone();
                    let ordinal = by_cut.entry(parents.clone()).or_insert(0);
                    if *ordinal > 0 {
                        parents.push(Name::from_u128(*ordinal as u128));
                    }
                    *ordinal += 1;
                    let n = body.derive_name_sorted(
                        "boolean",
                        key,
                        Role::Boolean(BooleanRole::Cut),
                        &parents,
                        cut,
                    );
                    zz.push(('c', zb, n, String::new(), zk.ends(g), zk.far(g)));
                    n
                }
            }
            Member::Stretch { pair, .. } => {
                let (a, b) = pair_faces(table, pair);
                let mut parents = vec![face_name(a), face_name(b)];
                let zb = parents.clone();
                let ordinal = by_pair.entry((a, b)).or_insert(0);
                if *ordinal > 0 {
                    parents.push(Name::from_u128(*ordinal as u128));
                }
                *ordinal += 1;
                let n = body.derive_name(
                    "boolean",
                    key,
                    Role::Boolean(BooleanRole::IntersectionEdge),
                    &parents,
                );
                journal.push(Event::Created(n));
                let ge = &table.edges[g];
                if ge.start == ge.end && zk.side(g, a, b).is_empty() {
                    let k = |f: FaceRef| format!("{:?}", &ops[f.op].surfaces[ops[f.op].faces[f.face].surface]).split(['(', ' ']).next().unwrap().to_string();
                    crate::name::ZZRING.lock().unwrap().insert(n, format!("{} {}", k(a), k(b)));
                }
                zz.push(('e', zb, n, zk.side(g, a, b), zk.edge(g, a, b), zk.far(g)));
                n
            }
        };
        ge_name.insert(g, n);
    }
    let edges: Vec<(EdgeId, Vec<GeId>)> =
        sources.edges.iter().map(|(e, v)| (*e, v.clone())).collect();
    let mut result_edges: BTreeSet<Name> = BTreeSet::new();
    for (e, gs) in &edges {
        let n = if let Some((op, x)) = whole_edge(gs) {
            placed[&(op, EntityId::Edge(x))]
        } else if gs.len() == 1 {
            ge_name[&gs[0]]
        } else {
            let mut ps: Vec<Name> = gs.iter().map(|g| ge_name[g]).collect();
            ps.sort();
            ps.dedup();
            let child = body.derive_name_sorted(
                "boolean",
                key,
                Role::Boolean(BooleanRole::Merged),
                &ps,
                0..ps.len(),
            );
            journal.push(Event::merged_all(ps, child));
            child
        };
        body.rename(EntityId::Edge(*e), n);
        result_edges.insert(n);
    }
    for (op, b) in ops.iter().enumerate() {
        for edge in b.edges() {
            let n = placed[&(op, EntityId::Edge(edge))];
            match kept_of_edge.get(&(op, edge)).map(Vec::len) {
                None | Some(0) => {
                    if !result_edges.contains(&n) {
                        journal.push(Event::Deleted(n));
                    }
                }
                Some(_) if rejoined.contains(&(op, edge)) => {}
                Some(1) if edge_count[&(op, edge)] == 1 => {
                    if result_edges.contains(&n) {
                        let g = kept_of_edge[&(op, edge)][0];
                        let x = &b.edges[edge];
                        if table.edges[g].interval != x.interval {
                            journal.push(Event::Modified(n));
                        }
                    }
                }
                Some(_) => {
                    let mut children: Vec<Name> = kept_of_edge[&(op, edge)]
                        .iter()
                        .map(|g| ge_name[g])
                        .collect();
                    children.sort();
                    journal.push(Event::Split {
                        parent: n,
                        children,
                    });
                }
            }
        }
    }
    // Vertices.
    let mut by_faces: BTreeMap<Vec<Name>, usize> = BTreeMap::new();
    let vertices: Vec<(VertexId, GvId)> = sources.vertices.iter().map(|(v, g)| (*v, *g)).collect();
    let mut result_vertices: BTreeSet<Name> = BTreeSet::new();
    for (v, g) in vertices {
        let gv = &table.vertices[g];
        let n = match gv.originals.first() {
            Some(o) => placed[&(o.op, EntityId::Vertex(o.vertex))],
            None => {
                let mut parents: Vec<Name> = gv.faces.iter().map(|&f| face_name(f)).collect();
                parents.sort();
                parents.dedup();
                let set = 0..parents.len();
                let zb = parents.clone();
                let ordinal = by_faces.entry(parents.clone()).or_insert(0);
                if *ordinal > 0 {
                    parents.push(Name::from_u128(*ordinal as u128));
                }
                *ordinal += 1;
                let n = body.derive_name_sorted(
                    "boolean",
                    key,
                    Role::Boolean(BooleanRole::IntersectionVertex),
                    &parents,
                    set,
                );
                journal.push(Event::Created(n));
                zz.push(('v', zb, n, zk.hand(g), zk.corner(g), zk.corner2(g)));
                n
            }
        };
        body.rename(EntityId::Vertex(v), n);
        result_vertices.insert(n);
    }
    for (op, b) in ops.iter().enumerate() {
        for vertex in b.vertices() {
            let n = placed[&(op, EntityId::Vertex(vertex))];
            if !result_vertices.contains(&n) {
                journal.push(Event::Deleted(n));
            }
        }
    }
    // A piece some of whose siblings are cut by all its cutters and more,
    // or by some of them: their own edges tell them apart.
    let bases: Vec<Vec<Name>> = zz.iter().filter(|z| z.0 == 'p').map(|z| z.1.clone()).collect();
    for z in zz.iter_mut().filter(|z| z.0 == 'p') {
        let within = |a: &[Name], b: &[Name]| a.iter().all(|x| b.contains(x));
        if bases.iter().any(|b| b[0] == z.1[0] && *b != z.1 && (within(b, &z.1) || within(&z.1, b))) {
            z.3 = z.4.clone();
        }
    }
    let new = zz_sum(zz, key);
    if std::env::var("RYUKEI_NAMES").is_ok_and(|v| v == "2") {
        let all: Vec<(EntityId, Name)> = body.faces().map(|f| (EntityId::Face(f), body.faces[f].name))
            .chain(body.edges().map(|e| (EntityId::Edge(e), body.edges[e].name)))
            .chain(body.vertices().map(|v| (EntityId::Vertex(v), body.vertices[v].name))).collect();
        for (x, n) in all {
            if let Some(m) = new.get(&n) { body.rename(x, *m); }
        }
        journal = journal.renamed(|n| new.get(&n).copied().unwrap_or(n));
    }
    journal
}


struct Zz<'a, F: Fn(FaceRef) -> Name> {
    ops: &'a [Body],
    table: &'a Table,
    kept: &'a [Kept],
    face_name: &'a F,
}
impl<F: Fn(FaceRef) -> Name> Zz<'_, F> {
    fn faces_of(&self, g: GeId) -> BTreeSet<FaceRef> {
        let mut out = BTreeSet::new();
        for m in &self.table.edges[g].members {
            match *m {
                Member::Stretch { pair, .. } => {
                    let (a, b) = self.table.pairs[pair];
                    out.insert(a);
                    out.insert(b);
                }
                Member::Edge(e) => {
                    let b = &self.ops[e.op];
                    for fin in b.edge_fins(e.edge) {
                        out.insert(FaceRef { op: e.op, face: b.loops[b.fins[fin].loop_].face });
                    }
                }
            }
        }
        out
    }
    fn names(&self, it: impl IntoIterator<Item = FaceRef>) -> String {
        let s: BTreeSet<Name> = it.into_iter().map(|f| (self.face_name)(f)).collect();
        format!("{s:?}")
    }
    /// Senses in which the kept pieces of `f` run `g`.
    fn senses(&self, g: GeId, f: FaceRef) -> Vec<bool> {
        let mut v = Vec::new();
        for k in self.kept.iter().filter(|k| k.piece.face == f) {
            for l in &k.piece.loops {
                if let Boundary::Arcs(a) = l {
                    for (h, s) in a {
                        if *h == g {
                            v.push(*s == crate::topo::Sense::Forward);
                        }
                    }
                }
            }
        }
        v
    }
    fn ends(&self, g: GeId) -> String {
        let e = &self.table.edges[g];
        let own = self.faces_of(g);
        let f = |v: GvId| self.names(self.table.vertices[v].faces.iter().copied().filter(|f| !own.contains(f)));
        format!("{}>{}", f(e.start), f(e.end))
    }
    fn turn(&self, g: GeId, f: FaceRef) -> i32 {
        use crate::geom::Surface;
        let b = &self.ops[f.op];
        let s: &Surface = &b.surfaces[b.faces[f.face].surface];
        let fr = match s {
            Surface::Cylinder(_) | Surface::Cone(_) | Surface::Sphere(_) | Surface::Torus(_) => s.frame(),
            _ => None,
        };
        let Some(fr) = fr else { return 0 };
        let e = &self.table.edges[g];
        let (x, y) = (fr.x().get(), fr.y().get());
        let mut total = 0.0;
        let mut last: Option<f64> = None;
        for i in 0..=64 {
            let t = e.interval[0] + (e.interval[1] - e.interval[0]) * i as f64 / 64.0;
            let d = e.curve.point(t) - fr.origin();
            let a = crate::math::atan2(d.dot(y), d.dot(x));
            if let Some(l) = last {
                let mut w = a - l;
                if w > std::f64::consts::PI { w -= 2.0 * std::f64::consts::PI }
                if w < -std::f64::consts::PI { w += 2.0 * std::f64::consts::PI }
                total += w;
            }
            last = Some(a);
        }
        (total / (2.0 * std::f64::consts::PI)).round() as i32
    }
    /// The edge run so that its first face's kept side is on its left:
    /// where it starts and ends, or how it goes round its faces.
    fn edge(&self, g: GeId, a: FaceRef, b: FaceRef) -> String {
        let s = self.senses(g, a);
        let t = self.senses(g, b);
        let run = match (s.as_slice(), t.as_slice()) {
            ([x], _) => Some(*x),
            (_, [y]) => Some(!*y),
            _ => None,
        };
        let e = &self.table.edges[g];
        let own = self.faces_of(g);
        let f = |v: GvId| self.names(self.table.vertices[v].faces.iter().copied().filter(|f| !own.contains(f)));
        let (p, q, k) = (f(e.start), f(e.end), if e.start == e.end { (self.turn(g, a), self.turn(g, b)) } else { (0, 0) });
        match run {
            Some(true) => format!("{p}>{q} {k:?}"),
            Some(false) => format!("{q}>{p} {:?}", (-k.0, -k.1)),
            None => format!("? {} {}", p.clone().min(q.clone()), p.max(q)),
        }
    }
    /// Which of the crossings two surfaces can have this one is: the way
    /// the edge runs along a cylinder's or cone's ruling, or how it turns.
    fn side(&self, g: GeId, a: FaceRef, b: FaceRef) -> String {
        use crate::geom::{Curve, Surface};
        let run = match (self.senses(g, a).as_slice(), self.senses(g, b).as_slice()) {
            ([x], _) => if *x { 1 } else { -1 },
            (_, [y]) => if *y { -1 } else { 1 },
            _ => return String::new(),
        };
        let e = &self.table.edges[g];
        let mut out = String::new();
        for f in [a, b] {
            let o = &self.ops[f.op];
            let s: &Surface = &o.surfaces[o.faces[f.face].surface];
            if let (Curve::Line(_), Surface::Cylinder(_) | Surface::Cone(_)) = (&e.curve, s) {
                let d = e.curve.point(e.interval[1]) - e.curve.point(e.interval[0]);
                let up = d.dot(s.frame().unwrap().z().get()) > 0.0;
                out += &format!("l{}", if up { run } else { -run });
            }
            let t = if e.start == e.end { self.turn(g, f) * run } else { 0 };
            if t != 0 { out += &format!("t{t}"); }
        }
        // No side: an open edge says where it ends, unless two planes meet.
        let flat = |f: FaceRef| matches!(&self.ops[f.op].surfaces[self.ops[f.op].faces[f.face].surface], Surface::Plane(_));
        if out.is_empty() && e.start != e.end && !(flat(a) && flat(b)) {
            return self.edge(g, a, b);
        }
        out
    }
    /// The way three faces go round a vertex.
    fn hand(&self, v: GvId) -> String {
        use crate::geom::Surface;
        let fs: Vec<FaceRef> = self.table.vertices[v].faces.iter().copied().collect();
        let curved = fs.iter().any(|f| !matches!(&self.ops[f.op].surfaces[self.ops[f.op].faces[f.face].surface], Surface::Plane(_)));
        if fs.len() != 3 || !curved { return String::new(); }
        self.corner(v)
    }
    /// The faces met along the edges on from each end.
    fn far(&self, g: GeId) -> String {
        let e = &self.table.edges[g];
        let f = |v: GvId| {
            let mut out: Vec<String> = self.table.edges.iter().enumerate()
                .filter(|(h, x)| *h != g && (x.start == v || x.end == v))
                .map(|(h, x)| format!("{}{}", self.names(self.faces_of(h)),
                    self.names(self.table.vertices[if x.start == v { x.end } else { x.start }].faces.iter().copied())))
                .collect();
            out.sort();
            out.concat()
        };
        let (p, q) = (f(e.start), f(e.end));
        format!("{} {}", p.clone().min(q.clone()), p.max(q))
    }
    /// How the kept pieces turn round a vertex: each piece's face, the
    /// face beyond the edge it comes in by and beyond the one it leaves by.
    fn corner(&self, v: GvId) -> String {
        let mut out: Vec<String> = Vec::new();
        for k in self.kept {
            for l in &k.piece.loops {
                let Boundary::Arcs(a) = l else { continue };
                for i in 0..a.len() {
                    let (g, s) = a[i];
                    let (h, _) = a[(i + 1) % a.len()];
                    let e = &self.table.edges[g];
                    let end = if s == crate::topo::Sense::Forward { e.end } else { e.start };
                    if end == v {
                        let x = |g: GeId| self.names(self.faces_of(g).into_iter().filter(|f| *f != k.piece.face));
                        out.push(format!("{:?}:{}>{};", (self.face_name)(k.piece.face), x(g), x(h)));
                    }
                }
            }
        }
        out.sort();
        out.concat()
    }
    fn corner2(&self, v: GvId) -> String {
        let mut out: Vec<String> = self.table.edges.iter()
            .enumerate()
            .filter(|(_, x)| x.start == v || x.end == v)
            .map(|(h, x)| format!("{}{}", self.names(self.faces_of(h)),
                self.names(self.table.vertices[if x.start == v { x.end } else { x.start }].faces.iter().copied())))
            .collect();
        out.sort();
        out.concat()
    }
    /// The edges round a piece, by their faces.
    fn piece(&self, k: usize) -> String {
        let p = &self.kept[k].piece;
        let mut out: Vec<String> = Vec::new();
        for l in &p.loops {
            if let Boundary::Arcs(a) = l {
                for &(g, _) in a {
                    out.push(self.names(self.faces_of(g).into_iter().filter(|f| *f != p.face)));
                }
            }
        }
        out.sort();
        out.dedup();
        out.concat()
    }
    fn piece2(&self, k: usize) -> String {
        let p = &self.kept[k].piece;
        let mut out: Vec<String> = Vec::new();
        for l in &p.loops {
            if let Boundary::Arcs(a) = l {
                for &(g, s) in a {
                    let e = &self.table.edges[g];
                    let (x, y) = if s == crate::topo::Sense::Forward { (e.start, e.end) } else { (e.end, e.start) };
                    let n = |v: GvId| self.names(self.table.vertices[v].faces.iter().copied());
                    let w = if e.start == e.end { self.turn(g, p.face) * if s == crate::topo::Sense::Forward { 1 } else { -1 } } else { 0 };
                    out.push(format!("{}{}{}{w}", self.names(self.faces_of(g).into_iter().filter(|f| *f != p.face)), n(x), n(y)));
                }
            }
        }
        out.sort();
        out.concat()
    }
}
fn zz_sum(zz: Vec<(char, Vec<Name>, Name, String, String, String)>, key: OpKey) -> BTreeMap<Name, Name> {
    let mut groups: BTreeMap<(char, Vec<Name>), Vec<(Name, [String; 3])>> = BTreeMap::new();
    for (k, b, n, x, y, z) in zz {
        let y = format!("{x}|{y}");
        let z = format!("{y}|{z}");
        groups.entry((k, b)).or_default().push((n, [x, y, z]));
    }
    let mut new = BTreeMap::new();
    for ((k, base), v) in groups {
        for (i, (n, d)) in v.iter().enumerate() {
            let level = if v.len() == 1 {
                0
            } else {
                1 + (0..3).find(|&i| v.iter().filter(|o| o.1[i] == d[i]).count() == 1).unwrap_or(3) as u8
            };
            let size = v.len() + if d[0].is_empty() { 0 } else { 1000 };
            crate::name::zz_mark(*n, k, level, size);
            let tell = match level { 0 | 1 => d[0].clone(), 2 => d[1].clone(), _ => format!("{}tied{i}", d[1]) };
            if !tell.is_empty() {
                use crate::name::Derive;
                let mut p = base.clone();
                p.push(Name::from_u128(OpKey::from_bytes(tell.as_bytes()).0));
                let m = Name::derive(key, Role::Boolean(BooleanRole::Merged), &p);
                crate::name::zz_mark(m, k, level, size);
                new.insert(*n, m);
            }
        }
    }
    new
}

/// The faces of other operands whose curves bound a piece of face `own`
/// along global edge `g`; in one body (a self-union), the other faces
/// whose curves do.
fn cutters_of(ops: &[Body], table: &Table, g: GeId, own: FaceRef) -> Vec<FaceRef> {
    let op = own.op;
    let mut out = Vec::new();
    for m in &table.edges[g].members {
        match *m {
            Member::Stretch { pair, .. } => {
                let (a, b) = pair_faces(table, pair);
                for f in [a, b] {
                    if (table.one && f != own) || (!table.one && f.op != op) {
                        out.push(f);
                    }
                }
            }
            Member::Edge(e)
                if table.one
                    && !ops[e.op]
                        .edge_fins(e.edge)
                        .any(|fin| ops[e.op].loops[ops[e.op].fins[fin].loop_].face == own.face) =>
            {
                let b = &ops[e.op];
                for fin in b.edge_fins(e.edge) {
                    out.push(FaceRef {
                        op: e.op,
                        face: b.loops[b.fins[fin].loop_].face,
                    });
                }
            }
            Member::Edge(e) if !table.one && e.op != op => {
                let b = &ops[e.op];
                for fin in b.edge_fins(e.edge) {
                    out.push(FaceRef {
                        op: e.op,
                        face: b.loops[b.fins[fin].loop_].face,
                    });
                }
            }
            Member::Edge(_) => {}
        }
    }
    out
}

/// The two faces of a pair, target or lower tool first.
fn pair_faces(table: &Table, pair: usize) -> (FaceRef, FaceRef) {
    let (a, b) = table.pairs[pair];
    if a.op <= b.op { (a, b) } else { (b, a) }
}

/// One journal of a division's sides (plan 12.D): each event once; a
/// split's children every side's together; an entity deleted only when
/// it is in none of the division's bodies (`live`, their names).
pub(crate) fn combine(sides: &[Journal], live: &BTreeSet<Name>) -> Journal {
    let mut out = Journal::new();
    // Events every side may give alike: a tool's entity placed (once per
    // side's tool name, so never alike), created, modified.
    let mut once: BTreeSet<(u8, Name)> = BTreeSet::new();
    let mut splits: BTreeMap<Name, BTreeSet<Name>> = BTreeMap::new();
    let mut order: Vec<Name> = Vec::new();
    for j in sides {
        for e in j.events() {
            match e {
                Event::Deleted(n) => {
                    if !live.contains(n) && once.insert((0, *n)) {
                        out.push(e.clone());
                    }
                }
                Event::Split { parent, children } => {
                    if !splits.contains_key(parent) {
                        order.push(*parent);
                    }
                    splits.entry(*parent).or_default().extend(children);
                }
                Event::Created(n) | Event::Modified(n) => {
                    let tag = if matches!(e, Event::Created(_)) { 1 } else { 2 };
                    if once.insert((tag, *n)) {
                        out.push(e.clone());
                    }
                }
                Event::Placed { to, .. } => {
                    if once.insert((3, *to)) {
                        out.push(e.clone());
                    }
                }
                _ => out.push(e.clone()),
            }
        }
    }
    for parent in order {
        out.push(Event::Split {
            parent,
            children: splits[&parent].iter().copied().collect(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::boolean::{BooleanOp, Tool, boolean};
    use crate::geom::{Rigid, Vector3};
    use crate::name::Derive;
    use crate::name::record::recording;
    use crate::name::{Name, OpKey, Role, ToolKey};
    use crate::primitive;
    use std::collections::BTreeMap;

    /// Plan 25.C: a boolean's names derived again under another key are
    /// that key's, pieces with their cutters, merges and intersection
    /// vertices included: every stretch it sorted by value is noted, and
    /// sorted again there.
    #[test]
    fn a_booleans_names_derived_again_are_the_other_keys() {
        // The inputs' names are derived under keys made from the boolean's,
        // so they follow it too: a piece's cutters, sorted by value, sort
        // otherwise under another key. Two crossing slots split the top
        // and bottom faces into four pieces each, every one cut by two
        // walls (plan 25.C's mutation 7: a rod alone splits no face).
        let (plate0, _) = primitive::block(OpKey(1), 1.0, 1.0, 0.2, &Rigid::IDENTITY).unwrap();
        let (rod0, _) = primitive::cylinder(OpKey(2), 0.1, 0.6, &Rigid::IDENTITY).unwrap();
        let (along_y0, _) = primitive::block(OpKey(3), 0.1, 1.4, 0.6, &Rigid::IDENTITY).unwrap();
        let (along_x0, _) = primitive::block(OpKey(4), 1.4, 0.1, 0.6, &Rigid::IDENTITY).unwrap();
        let cut = |k: OpKey| {
            let under = |tag: &[u8], b: &crate::topo::Body| {
                let key = OpKey::from_bytes(&[tag, &k.0.to_le_bytes()].concat());
                b.renamed(|n| Name::derive(key, Role::Merged, &[n]))
                    .expect("distinct")
            };
            let (plate, rod, along_y, along_x) = (
                under(b"plate\0", &plate0),
                under(b"rod\0", &rod0),
                under(b"along_y\0", &along_y0),
                under(b"along_x\0", &along_x0),
            );
            let tool = |n: u128, body, x, y| Tool {
                key: ToolKey(n),
                body,
                place: Rigid::translation(Vector3::new(x, y, -0.2)),
            };
            boolean(
                k,
                BooleanOp::Subtract,
                &plate,
                &[
                    tool(1, &rod, 0.75, 0.3),
                    tool(2, &along_y, 0.3, -0.2),
                    tool(3, &along_x, -0.2, 0.6),
                ],
            )
            .unwrap()
        };
        for to in (40..48).map(OpKey) {
            let from = OpKey(39);
            let ((a, ja), d) = recording(|| cut(from));
            let (b, jb) = cut(to);
            let memo = std::cell::RefCell::new(BTreeMap::new());
            let f = |n| d.rekey(from, to, n, &mut memo.borrow_mut());
            let renamed = a.renamed(f).expect("distinct");
            assert_eq!(renamed.dump(), b.dump(), "{to:?}");
            // Events in any order (they come in name order), a split's
            // children as a set.
            let events = |j: &crate::name::Journal| {
                let mut v: Vec<String> = j
                    .events()
                    .iter()
                    .map(|e| match e {
                        crate::name::Event::Split { parent, children } => {
                            let mut c = children.clone();
                            c.sort();
                            format!("split {parent:?} {c:?}")
                        }
                        e => format!("{e:?}"),
                    })
                    .collect();
                v.sort();
                v
            };
            assert_eq!(events(&ja.renamed(f)), events(&jb), "{to:?}");
        }
    }
}
