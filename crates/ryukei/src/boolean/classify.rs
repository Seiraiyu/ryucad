//! Classification: where each piece lies against every other operand.
//!
//! Pieces of one operand joined across an edge that nothing of another
//! operand touches (a piece of the operand's own edge, with no stretch,
//! no other operand's edge and no other operand's face along it) can't be
//! separated by another operand's boundary, so they form a group with one
//! class against each other operand. Each group gets one point inside one
//! of its pieces, just off its longest boundary arc, classified by a
//! certified ray cast ([`point_in_body`]). A piece lying in a face of
//! another operand on the same surface (by the table's coincident pairs)
//! is on that operand, with the same or the opposite outward normal, and
//! needs no ray.

use super::table::{Boundary, Ge, GeId, Member, Table};
use super::{FaceRef, Fail, face_tolerance};
use crate::geom::{Box3, Curve, Point2, Point3, Surface, Vector2, Vector3};
use crate::intersect::{
    Inclusion, Place, edge_distance, face_box, far_in_body, point_in_body_in, point_in_face,
};
use crate::split::Piece;
use crate::tol::{LINEAR_RESOLUTION, Tolerance};
use crate::topo::{Body, Sense};
use crate::work::Meter;
use std::collections::{BTreeMap, BTreeSet};

/// Where a piece lies against another operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    In,
    Out,
    /// In a face of the operand, on one surface; `same` when their
    /// outward normals agree.
    On {
        same: bool,
    },
}

/// Each piece's class against every operand, `None` against its own.
pub(crate) fn classify(
    ops: &[Body],
    table: &Table,
    pieces: &[Piece],
    m: &Meter,
) -> Result<Vec<Vec<Option<Class>>>, Fail> {
    classify_with(ops, table, pieces, &|_, _| true, m)
}

/// [`classify`], casting rays only where `rays(op, other)` says a piece
/// of operand `op` needs its class against operand `other` (a sheet
/// has no inside to cast into; plan 12.D). Classes not asked for are
/// `None`, but for pieces lying in another operand's faces, which are
/// `On` whatever is asked.
pub(crate) fn classify_with(
    ops: &[Body],
    table: &Table,
    pieces: &[Piece],
    rays: &(dyn Fn(usize, usize) -> bool + Sync),
    m: &Meter,
) -> Result<Vec<Vec<Option<Class>>>, Fail> {
    let groups = groups(ops, table, pieces);
    let boxes: Vec<Option<Box3>> = ops
        .iter()
        .map(|b| b.faces().map(|f| face_box(b, f)).reduce(|x, y| x.union(&y)))
        .collect();
    // Faces with a coincident partner, each boxed once (grown by its
    // boundary's tolerance), so a piece's point skips partners far off.
    let mut reach: BTreeMap<FaceRef, Box3> = BTreeMap::new();
    for c in &table.coincident {
        for f in [c.a, c.b] {
            reach.entry(f).or_insert_with(|| {
                let b = &ops[f.op];
                face_box(b, f.face).grow(2.0 * face_tolerance(b, f.face))
            });
        }
    }
    // Points inside pieces, and pieces lying on other operands' faces.
    let on: Vec<BTreeMap<usize, Class>> = m
        .par_map(pieces, |_, p| coincident(ops, table, &reach, p))
        // The first failure in order, not the first a thread found.
        .into_iter()
        .collect::<Result<_, _>>()?;
    // One ray cast per group and other operand.
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, &g) in groups.iter().enumerate() {
        members.entry(g).or_default().push(i);
    }
    let lists: Vec<Vec<usize>> = members.into_values().collect();
    let found: Vec<Vec<(usize, Vec<Option<Class>>)>> = m
        .par_map(&lists, |m, list| {
            let classes = group_classes(ops, table, pieces, &on, &boxes, rays, list, m)?;
            Ok(list.iter().map(|&i| (i, classes.clone())).collect())
        })
        // The first failure in order, not the first a thread found.
        .into_iter()
        .collect::<Result<_, Fail>>()?;
    let mut out = vec![Vec::new(); pieces.len()];
    for (i, classes) in found.into_iter().flatten() {
        let mut c = classes;
        for (&j, &k) in &on[i] {
            c[j] = Some(k);
        }
        out[i] = c;
    }
    sides_differ(ops, table, pieces, &out, m)?;
    Ok(out)
}

/// The sine of the least angle two faces are taken to cross at in
/// [`sides_differ`]: under it they may only touch.
const CROSSING: f64 = 1e-3;

/// Refuses classes a [`Table::watched`] edge contradicts (#2344). Where two
/// operands' faces cross along an edge inside both, each face goes from out
/// of the other operand to in it there, so the pieces of it either side
/// differ. They come out alike where the section isn't closed: a box whose
/// floor is a nanometre off the height its side touches a cone at has its
/// sides cut and its floor not, so every piece of the box is joined round
/// the floor into one group, all in the cone, and a unite drops the box.
fn sides_differ(
    ops: &[Body],
    table: &Table,
    pieces: &[Piece],
    classes: &[Vec<Option<Class>>],
    m: &Meter,
) -> Result<(), Fail> {
    if table.suspect.is_empty() && !m.in_second_look() {
        return Ok(());
    }
    // The pieces either side of each such edge, on each face.
    let mut sides: BTreeMap<(GeId, FaceRef), Vec<usize>> = BTreeMap::new();
    for (i, p) in pieces.iter().enumerate() {
        for l in &p.loops {
            if let Boundary::Arcs(a) = l {
                for &(g, _) in a.iter().filter(|a| table.watched(a.0, m)) {
                    sides.entry((g, p.face)).or_default().push(i);
                }
            }
        }
    }
    for (g, e) in table.edges.iter().enumerate() {
        // An operand's own edge may touch a face and go no further.
        if !table.watched(g, m) || e.members.iter().any(|m| matches!(m, Member::Edge(_))) {
            continue;
        }
        for &member in &e.members {
            let Member::Stretch { pair, .. } = member else {
                continue;
            };
            let (a, b) = table.pairs[pair];
            let mid = e.curve.point((e.interval[0] + e.interval[1]) / 2.0);
            if !cross(ops, a, b, mid) {
                continue;
            }
            // Two uses on a face: the edge is inside it, not its boundary.
            let either = |f: FaceRef| match sides.get(&(g, f)).map(Vec::as_slice) {
                Some(&[i, j]) => Some([i, j]),
                _ => None,
            };
            let (Some(on_a), Some(on_b)) = (either(a), either(b)) else {
                continue;
            };
            for ([i, j], other) in [(on_a, b), (on_b, a)] {
                let of = |i: usize| classes[i][other.op];
                if of(i).is_some() && of(i) == of(j) {
                    return Err(Fail::Uncertain(pieces[i].face, other));
                }
            }
        }
    }
    Ok(())
}

/// Whether two faces' surfaces cross at `p`, at an angle past
/// [`CROSSING`].
fn cross(ops: &[Body], a: FaceRef, b: FaceRef, p: Point3) -> bool {
    let normal = |f: FaceRef| {
        let surface = &ops[f.op].surfaces[ops[f.op].faces[f.face].surface];
        let (u, v) = surface.project(p).param;
        surface.normal(u, v)
    };
    match (normal(a), normal(b)) {
        (Some(x), Some(y)) => Vector3::from(x).cross(Vector3::from(y)).length() > CROSSING,
        _ => false,
    }
}

/// Each piece's group, as the least piece index in it.
pub(crate) fn groups(ops: &[Body], table: &Table, pieces: &[Piece]) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..pieces.len()).collect();
    fn find(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    // Global edges some face of another operand uses.
    let mut used_by: BTreeMap<GeId, Vec<usize>> = BTreeMap::new();
    for (f, w) in &table.faces {
        let ges = w
            .loops
            .iter()
            .flat_map(|l| match l {
                Boundary::Arcs(a) => a.iter().map(|x| x.0).collect(),
                Boundary::Lone(_) => Vec::new(),
            })
            .chain(w.interior.iter().copied());
        for g in ges {
            let list = used_by.entry(g).or_default();
            if !list.contains(&f.op) {
                list.push(f.op);
            }
        }
    }
    let untouched = |g: GeId, op: usize| -> bool {
        let e = &table.edges[g];
        e.members
            .iter()
            .all(|m| matches!(m, Member::Edge(r) if r.op == op))
            && used_by.get(&g).is_none_or(|l| l.iter().all(|&o| o == op))
    };
    let mut by_edge: BTreeMap<GeId, Vec<usize>> = BTreeMap::new();
    for (i, p) in pieces.iter().enumerate() {
        for l in &p.loops {
            if let Boundary::Arcs(a) = l {
                for &(g, _) in a {
                    by_edge.entry(g).or_default().push(i);
                }
            }
        }
    }
    let _ = ops;
    for (g, list) in by_edge {
        for w in list.windows(2) {
            let (a, b) = (w[0], w[1]);
            let op = pieces[a].face.op;
            if pieces[b].face.op != op || !untouched(g, op) {
                continue;
            }
            let (x, y) = (find(&mut parent, a), find(&mut parent, b));
            if x != y {
                parent[x.max(y)] = x.min(y);
            }
        }
    }
    (0..pieces.len()).map(|i| find(&mut parent, i)).collect()
}

/// The classes of a piece lying in faces of other operands on the same
/// surface.
///
/// A partner whose box (grown by twice its boundary's tolerance, in
/// `reach`) doesn't hold the piece's point is outside it without a ray:
/// the point is then further than any tolerance from its boundary, so
/// [`point_in_face`] could only say `Outside`.
fn coincident(
    ops: &[Body],
    table: &Table,
    reach: &BTreeMap<FaceRef, Box3>,
    p: &Piece,
) -> Result<BTreeMap<usize, Class>, Fail> {
    let mut out = BTreeMap::new();
    let partners: Vec<(FaceRef, bool)> = table
        .coincident
        .iter()
        .filter_map(|c| {
            if c.a == p.face {
                Some((c.b, c.same))
            } else if c.b == p.face {
                Some((c.a, c.same))
            } else {
                None
            }
        })
        .collect();
    if partners.is_empty() {
        return Ok(out);
    }
    let (q, _) = inner_point(ops, table, p, 0).ok_or(Fail::Uncertain(p.face, p.face))?;
    for (g, same) in partners {
        if reach
            .get(&g)
            .is_some_and(|b| !b.contains_with_tol(q, Tolerance::RESOLUTION))
        {
            continue;
        }
        let gb = &ops[g.op];
        let surface = &gb.surfaces[gb.faces[g.face].surface];
        let (u, v) = surface.project(q).param;
        let place =
            point_in_face(gb, g.face, Point2::new(u, v)).map_err(|_| Fail::Uncertain(p.face, g))?;
        match place {
            Place::Inside => {
                let fs = ops[p.face.op].faces[p.face.face].sense;
                let gs = gb.faces[g.face].sense;
                out.insert(
                    g.op,
                    Class::On {
                        same: same == (fs == gs),
                    },
                );
            }
            Place::Outside => {}
            // The middle of a piece can't be on the other face's boundary:
            // the boundary was imprinted.
            _ => return Err(Fail::Uncertain(p.face, g)),
        }
    }
    Ok(out)
}

/// The classes of a group of pieces against every other operand, from a
/// point inside one of them.
#[allow(clippy::too_many_arguments)]
fn group_classes(
    ops: &[Body],
    table: &Table,
    pieces: &[Piece],
    on: &[BTreeMap<usize, Class>],
    boxes: &[Option<Box3>],
    rays: &(dyn Fn(usize, usize) -> bool + Sync),
    list: &[usize],
    m: &Meter,
) -> Result<Vec<Option<Class>>, Fail> {
    let op = pieces[list[0]].face.op;
    let mut out: Vec<Option<Class>> = vec![None; ops.len()];
    // Points inside the pieces, each found once however many operands it
    // is classified against.
    let mut points: BTreeMap<(usize, usize), Option<Point3>> = BTreeMap::new();
    let mut point = |i: usize, attempt: usize| {
        *points
            .entry((i, attempt))
            .or_insert_with(|| inner_point(ops, table, &pieces[i], attempt).map(|(p, _)| p))
    };
    for j in 0..ops.len() {
        if j == op || !rays(op, j) {
            continue;
        }
        if list.iter().all(|&i| on[i].contains_key(&j)) {
            continue;
        }
        let mut class = None;
        'pieces: for &i in list.iter().filter(|&&i| !on[i].contains_key(&j)) {
            for attempt in 0..4 {
                let Some(p) = point(i, attempt) else {
                    continue;
                };
                if boxes[j].is_none_or(|b| !b.grow(1e-6).intersects(&Box3::from_point(p))) {
                    class = Some(Class::Out);
                    break 'pieces;
                }
                match point_in_body_in(&ops[j], p, m) {
                    Ok(Inclusion::Inside) => {
                        class = Some(Class::In);
                        break 'pieces;
                    }
                    Ok(Inclusion::Outside) => {
                        class = Some(Class::Out);
                        break 'pieces;
                    }
                    Ok(Inclusion::Boundary) | Err(_) => {}
                }
            }
        }
        // A sliver between curves tangent at one end can be within tolerance
        // of the other body at its middle, and clear of it near its wide end
        // (#2356). Only of pieces the other body cut: a box at a cone's tip
        // that nothing cuts may be too small to tell, and a point of it that
        // is clear of the cone would lose the pocket (#2337). Nor where the
        // two bodies meet along an edge known, or ending at its vertex, only
        // more widely than a touch: the pieces beside it can't be told so
        // finely. Nor where the group reaches a cone's tip, by the same rule as
        // a curve's that leaves an edge there.
        if class.is_none() && m.may_look_again() {
            let cut = |i: usize| {
                pieces[i].loops.iter().any(|l| match l {
                    Boundary::Arcs(arcs) => arcs
                        .iter()
                        .any(|&(g, _)| table.edges[g].pcurves.keys().any(|f| f.op == j)),
                    Boundary::Lone(_) => false,
                })
            };
            let wide = table.edges.iter().any(|e| {
                let gap = [(e.start, 0), (e.end, 1)]
                    .map(|(v, k)| {
                        e.curve
                            .point(e.interval[k])
                            .distance(table.vertices[v].point)
                    })
                    .into_iter()
                    .fold(e.tolerance, f64::max);
                gap > crate::tol::TOUCH_TOLERANCE
                    && e.pcurves.keys().any(|f| f.op == op)
                    && e.pcurves.keys().any(|f| f.op == j)
            });
            let tip = at_a_tip([&ops[op], &ops[j]], table, pieces, list);
            class = list
                .iter()
                .filter(|&&i| !on[i].contains_key(&j) && cut(i) && !wide && !tip)
                .flat_map(|&i| (0..4).flat_map(move |arc| [0.875, 0.125].map(|f| (i, arc, f))))
                .find_map(|(i, arc, part)| {
                    let (p, _) = inner_point_at(ops, table, &pieces[i], arc, part)?;
                    match point_in_body_in(&ops[j], p, m) {
                        Ok(Inclusion::Inside) => Some(Class::In),
                        Ok(Inclusion::Outside) => Some(Class::Out),
                        Ok(Inclusion::Boundary) | Err(_) => None,
                    }
                });
        }
        let face = pieces[list[0]].face;
        let other = ops[j]
            .faces()
            .next()
            .map_or(face, |f| FaceRef { op: j, face: f });
        out[j] = Some(class.ok_or(Fail::Uncertain(face, other))?);
    }
    Ok(out)
}

/// What becomes of a piece of the operand's face with these classes:
/// dropped, or kept, reversed or not.
pub(crate) type Keeps<'a> = &'a dyn Fn(usize, &[Option<Class>]) -> Option<bool>;

/// Pieces whose class their own edges contradict, between bodies where a
/// cone's face reaches the other's box: the first such piece's face, and a
/// face of the body it was classed against (#2355, #2351).
///
/// Cuts within a touch's reach are taken for touches. A small box at a
/// cone's tip can meet it in nothing else, and so can a corner of any box
/// that a lid tens of nanometres off a touch cuts from a cone's side. Then
/// nothing cuts the box's faces and one point, just off the longest edge,
/// speaks for all of the box: it came back whole from an intersection.
/// Every piece of an edge of the piece's
/// own body, with nothing of another along it, must lie where the piece
/// does: one certified on the other side, farther from the boundary than a
/// touch reaches ([`crate::tol::touch_reach`]), means a cut is missing.
/// A piece on another body's face is not asked.
///
/// Nor does a contradiction matter where the piece lies in another tool,
/// every one of its own edges certified in it: [`super::select`] settles
/// such a piece by that tool, whatever its other classes are.
///
/// `keeps` says what a piece of an operand's face with such classes
/// becomes: [`super::select`]'s rule.
pub(crate) fn contradicted(
    ops: &[Body],
    table: &Table,
    pieces: &[Piece],
    classes: &[Vec<Option<Class>>],
    keeps: Keeps,
    m: &Meter,
) -> Option<Fail> {
    if let Some(f) = beside_loose_ends(ops, table, pieces, classes, keeps, m) {
        return Some(f);
    }
    let cones = Cones::of(ops);
    let own = |i: usize| {
        pieces[i]
            .loops
            .iter()
            .flat_map(|l| match l {
                Boundary::Arcs(arcs) => &arcs[..],
                Boundary::Lone(_) => &[],
            })
            .map(|&(g, _)| g)
            .filter(|&g| matches!(table.edges[g].members[..], [Member::Edge(_)]))
    };
    // The pieces to ask about, with each edge piece and the other body:
    // pieces of the body's own edges, with nothing of another along them.
    let mut asked: Vec<(usize, FaceRef, bool, (GeId, usize))> = Vec::new();
    for (i, (p, class)) in pieces.iter().zip(classes).enumerate() {
        let Some(partners) = cones.partners.get(&p.face.op) else {
            continue;
        };
        let edges: Vec<(GeId, [Point3; 3])> =
            own(i).map(|g| (g, samples(&table.edges[g]))).collect();
        for (&o, &face) in partners {
            let inside = match class[o] {
                Some(Class::In) => true,
                Some(Class::Out) => false,
                Some(Class::On { .. }) | None => continue,
            };
            // Far from a body the piece is outside of, an edge contradicts
            // nothing: most, where a plate meets a thousand tools.
            let near = |g: GeId, at: &[Point3; 3]| {
                let depth = crate::tol::touch_reach(table.edges[g].tolerance);
                at.iter().any(|&p| !clear_of(&cones.boxes[o], p, depth))
            };
            asked.extend(
                edges
                    .iter()
                    .filter(|(g, at)| inside || near(*g, at))
                    .map(|&(g, _)| (i, face, inside, (g, o))),
            );
        }
    }
    // Where each edge piece lies against each body, once.
    let keys: Vec<(GeId, usize)> = asked
        .iter()
        .map(|a| a.3)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let found = m.par_map(&keys, |m, &(g, o)| {
        sides(&ops[o], &cones.boxes[o], &table.edges[g], m)
    });
    asked.into_iter().find_map(|(piece, face, inside, key)| {
        let [out, into] = found[keys.binary_search(&key).ok()?];
        let wrong = if inside { out } else { into };
        let settled = || {
            let mine = pieces[piece].face.op;
            (1..ops.len()).any(|t| {
                t != key.1
                    && t != mine
                    && classes[piece][t] == Some(Class::In)
                    && own(piece).all(|g| {
                        sides(&ops[t], &cones.boxes[t], &table.edges[g], m) == [false, true]
                    })
            })
        };
        (wrong && !settled()).then_some(Fail::Uncertain(pieces[piece].face, face))
    })
}

/// The refusal where a cut ends inside a piece's face and the piece lies on
/// both sides of the body that made the cut: some of the cut is missing,
/// and one point speaks for all of the piece (#2504). A box's edge 10 nm
/// off a sphere left the sphere's face with such a cut, and the whole
/// sphere came back, or none of it. A loose end contradicts nothing by
/// itself: right bodies have them, where what is missing is a sliver.
/// Nor does a piece on both sides, where the part on the other side is
/// kept or dropped as the piece is: with several tools, faces of two that
/// touch along a line can leave such a piece inside a third.
fn beside_loose_ends(
    ops: &[Body],
    table: &Table,
    pieces: &[Piece],
    classes: &[Vec<Option<Class>>],
    keeps: Keeps,
    m: &Meter,
) -> Option<Fail> {
    super::divide::loose_ends(table, pieces)
        .into_iter()
        .find_map(|(i, g, by)| {
            let inside = match classes[i][by.op] {
                Some(Class::In) => true,
                Some(Class::Out) => false,
                Some(Class::On { .. }) | None => return None,
            };
            let depth = crate::tol::touch_reach(table.edges[g].tolerance);
            let own = pieces[i].face.op;
            // What can't be told contradicts nothing.
            let lies = |o: usize, x| far_in_body(&ops[o], x, depth, m).unwrap_or(None);
            let wrong = either_side(ops, table, pieces, i, g).into_iter().any(|x| {
                if lies(by.op, x).is_none_or(|found| found == inside) {
                    return false;
                }
                let there: Vec<Option<Class>> = classes[i]
                    .iter()
                    .enumerate()
                    .map(|(o, &class)| match class {
                        Some(_) if o != own => match lies(o, x) {
                            Some(true) => Some(Class::In),
                            Some(false) => Some(Class::Out),
                            None => class,
                        },
                        _ => class,
                    })
                    .collect();
                keeps(own, &there) != keeps(own, &classes[i])
            });
            wrong.then_some(Fail::Uncertain(pieces[i].face, by))
        })
}

/// Points of a piece either side of the cut `g` that ends inside it: a
/// quarter, half and three quarters along the cut, and from there half the
/// way to the nearest other arc of the piece or end of the cut, so that no
/// step leaves the piece it starts in. Each start and each point must be on
/// the face, by [`point_in_face`]: where another tool swallows both, a cut
/// may run on past the face's own edge. And points all over a closed face
/// that only such cuts are on, where it is all one piece.
fn either_side(ops: &[Body], table: &Table, pieces: &[Piece], i: usize, g: GeId) -> Vec<Point3> {
    let p = &pieces[i];
    let e = &table.edges[g];
    let b = &ops[p.face.op];
    let surface = &b.surfaces[b.faces[p.face.face].surface];
    let mut out = Vec::new();
    let mut uses: BTreeMap<GeId, usize> = BTreeMap::new();
    for l in &p.loops {
        if let Boundary::Arcs(arcs) = l {
            for &(h, _) in arcs {
                *uses.entry(h).or_default() += 1;
            }
        }
    }
    // The slit may be too narrow to tell its sides apart.
    let [[u0, u1], [v0, v1]] = surface.domain();
    let alone = pieces.iter().filter(|q| q.face == p.face).count() == 1;
    if alone && uses.values().all(|&n| n == 2) && [u0, u1, v0, v1].iter().all(|x| x.is_finite()) {
        for [a, c] in [[0.37, 0.41], [0.63, 0.23], [0.13, 0.71], [0.87, 0.59]] {
            out.push(surface.point(u0 + a * (u1 - u0), v0 + c * (v1 - v0)));
        }
    }
    let on_face = |u, v| {
        let at = point_in_face(b, p.face.face, Point2::new(u, v));
        !matches!(at, Ok(Place::Outside) | Err(_))
    };
    let ends = e.interval.map(|t| e.curve.point(t));
    for x in samples(e) {
        let t = e.curve.project(x).param;
        let (u, v) = surface.project(x).param;
        if !on_face(u, v) {
            continue;
        }
        let s = surface.eval(u, v);
        let across = s.du.cross(s.dv).cross(e.curve.eval(t).d1);
        let length = across.length();
        if length == 0.0 || !length.is_finite() {
            continue;
        }
        let room = uses
            .keys()
            .filter(|&&h| h != g)
            .map(|&h| edge_distance(&table.edges[h].curve, table.edges[h].interval, x))
            .chain(ends.map(|q| q.distance(x)))
            .fold(f64::INFINITY, f64::min)
            / 2.0;
        for side in [1.0, -1.0] {
            let q = x + across * (side * room / length);
            let (u, v) = surface.project(q).param;
            if on_face(u, v) {
                out.push(surface.point(u, v));
            }
        }
    }
    out
}

/// The bodies' boxes, and which bodies a cone of one brings together.
#[derive(Default)]
struct Cones {
    boxes: Vec<Option<Box3>>,
    /// Each body's partners, in order, with a cone's face whose box is
    /// in, or a touch's reach from, the other's box.
    partners: BTreeMap<usize, BTreeMap<usize, FaceRef>>,
}

impl Cones {
    fn of(ops: &[Body]) -> Self {
        let mut cones: Vec<(FaceRef, Box3)> = Vec::new();
        for (op, b) in ops.iter().enumerate() {
            for face in b.faces() {
                let surface = &b.surfaces[b.faces[face].surface];
                if matches!(surface, Surface::Cone(_)) {
                    let reach = face_box(b, face).grow(face_tolerance(b, face));
                    cones.push((FaceRef { op, face }, reach));
                }
            }
        }
        // Without a cone nothing is asked of the boxes.
        if cones.is_empty() {
            return Self::default();
        }
        let boxes: Vec<Option<Box3>> = ops
            .iter()
            .map(|b| b.faces().map(|f| face_box(b, f)).reduce(|x, y| x.union(&y)))
            .collect();
        let near = crate::tol::touch_reach(LINEAR_RESOLUTION);
        let mut partners: BTreeMap<usize, BTreeMap<usize, FaceRef>> = BTreeMap::new();
        for (f, reach) in cones {
            for (o, bx) in boxes.iter().enumerate() {
                let meets = |b: &Box3| b.grow(near).intersects(&reach);
                if o != f.op && bx.as_ref().is_some_and(meets) {
                    for (a, b) in [(f.op, o), (o, f.op)] {
                        partners.entry(a).or_default().entry(b).or_insert(f);
                    }
                }
            }
        }
        Self { boxes, partners }
    }
}

/// Whether an edge of the pieces comes within a touch's reach of the tip of
/// a cone that one of the bodies has.
fn at_a_tip(bodies: [&Body; 2], table: &Table, pieces: &[Piece], list: &[usize]) -> bool {
    let tips: Vec<Point3> = bodies
        .iter()
        .flat_map(|b| b.faces().map(|f| &b.surfaces[b.faces[f].surface]))
        .filter_map(|s| match s {
            Surface::Cone(c) => Some(s.point(0.0, c.apex_v())),
            _ => None,
        })
        .collect();
    let near = |g: GeId| {
        let e = &table.edges[g];
        let [a, z] = e.interval;
        let touch = crate::tol::touch_reach(e.tolerance);
        tips.iter().any(|&tip| {
            let t = e.curve.project(tip).param.clamp(a, z);
            [a, t, z]
                .iter()
                .any(|&t| e.curve.point(t).distance(tip) <= touch)
        })
    };
    list.iter()
        .flat_map(|&i| &pieces[i].loops)
        .any(|l| match l {
            Boundary::Arcs(arcs) => arcs.iter().any(|&(g, _)| near(g)),
            Boundary::Lone(_) => false,
        })
}

/// The points of an edge piece that [`sides`] asks about: at a quarter,
/// half and three quarters of it.
fn samples(e: &Ge) -> [Point3; 3] {
    let [a, b] = e.interval;
    [1.0, 2.0, 3.0].map(|k| e.curve.point(a + (b - a) * k / 4.0))
}

/// Whether a point is farther than `depth` from a body's box: outside it.
fn clear_of(bx: &Option<Box3>, p: Point3, depth: f64) -> bool {
    bx.is_none_or(|bx| !bx.grow(depth).intersects(&Box3::from_point(p)))
}

/// Whether an operand's edge piece is certified to be outside `body`
/// somewhere, and inside it somewhere, each by more than a touch's reach.
fn sides(body: &Body, bx: &Option<Box3>, e: &Ge, m: &Meter) -> [bool; 2] {
    let mut out = [false; 2];
    let depth = crate::tol::touch_reach(e.tolerance);
    for p in samples(e) {
        let inside = if clear_of(bx, p, depth) {
            Some(false)
        } else {
            // What can't be told contradicts nothing.
            far_in_body(body, p, depth, m).unwrap_or(None)
        };
        if let Some(inside) = inside {
            out[usize::from(inside)] = true;
        }
    }
    out
}

/// A point inside a piece, a little way off one of its boundary arcs to
/// the piece's side: off the longest arc of its first loop, at a distance
/// that shrinks with `attempt` and stays under half the way to the rest
/// of the boundary, so it can't cross into another region however the
/// surface's parameters are scaled; or the lone vertex of a piece with
/// only lone vertices. Also returns its parameters.
pub(crate) fn inner_point(
    ops: &[Body],
    table: &Table,
    p: &Piece,
    attempt: usize,
) -> Option<(Point3, Point2)> {
    inner_point_at(ops, table, p, attempt, 0.5)
}

/// [`inner_point`], off the arc at the fraction `part` of the way along it.
fn inner_point_at(
    ops: &[Body],
    table: &Table,
    p: &Piece,
    attempt: usize,
    part: f64,
) -> Option<(Point3, Point2)> {
    let b = &ops[p.face.op];
    let face = &b.faces[p.face.face];
    let surface = &b.surfaces[face.surface];
    let sigma = if face.sense == Sense::Forward {
        1.0
    } else {
        -1.0
    };
    // Arcs of every loop, longest first by their pcurves' chords, with
    // their places in the loops.
    let mut arcs: Vec<(f64, GeId, Sense, (usize, usize))> = Vec::new();
    for (li, l) in p.loops.iter().enumerate() {
        if let Boundary::Arcs(a) = l {
            for (ai, &(g, s)) in a.iter().enumerate() {
                let e = &table.edges[g];
                let (c, map) = &e.pcurves[&p.face];
                let [s0, s1] = e.interval.map(|t| map[0] + map[1] * t);
                let len = (0..8)
                    .map(|k| {
                        let at = |k: i32| c.point(s0 + (s1 - s0) * f64::from(k) / 8.0);
                        at(k).distance(at(k + 1))
                    })
                    .sum();
                arcs.push((len, g, s, (li, ai)));
            }
        }
    }
    if arcs.is_empty() {
        // A whole closed face: any point of it.
        let [[u0, u1], [v0, v1]] = surface.domain();
        let u = if u0.is_finite() && u1.is_finite() {
            0.37 * u0 + 0.63 * u1
        } else {
            0.0
        };
        let v = if v0.is_finite() && v1.is_finite() {
            0.41 * v0 + 0.59 * v1
        } else {
            0.0
        };
        return Some((surface.point(u, v), Point2::new(u, v)));
    }
    arcs.sort_by(|x, y| y.0.total_cmp(&x.0));
    let (_, g, s, place) = arcs[attempt % arcs.len()];
    let e = &table.edges[g];
    let (c, map) = &e.pcurves[&p.face];
    let [s0, s1] = e.interval.map(|t| map[0] + map[1] * t);
    let (a, z) = match s {
        Sense::Forward => (s0, s1),
        Sense::Reversed => (s1, s0),
    };
    let here = if part == 0.5 {
        (a + z) / 2.0
    } else {
        a + (z - a) * part
    };
    let mid = c.point(here);
    let ev = c.eval(here);
    let dir = if z >= a { 1.0 } else { -1.0 };
    let t = ev.d1 * dir;
    let n = t.length();
    if n == 0.0 {
        return None;
    }
    // The piece is on the left of its loops (on the right on a reversed
    // face).
    let left = Vector2::new(-t.y, t.x) / n * sigma;
    // Distances along the surface, never in its parameters: a step
    // along the parameters is no step along the surface (a band round a
    // small cylinder is far shorter across, in metres, than a fraction of
    // its length round, in radians), and a pcurve may lie a period round
    // from its neighbour's. The distance from `x` to an arc's edge:
    let from = |h: GeId, x: Point3| {
        let e = &table.edges[h];
        let [a, b] = e.interval;
        let (lo, hi) = (a.min(b), a.max(b));
        let foot = e.curve.project(x);
        let t = match e.curve.period() {
            Some(p) => lo + (foot.param - lo).rem_euclid(p),
            None => foot.param,
        };
        if t >= lo && t <= hi {
            foot.distance
        } else {
            e.curve
                .point(lo)
                .distance(x)
                .min(e.curve.point(hi).distance(x))
        }
    };
    let boundary = || {
        p.loops.iter().enumerate().flat_map(|(li, l)| match l {
            Boundary::Arcs(a) => a
                .iter()
                .enumerate()
                .map(move |(ai, &(h, _))| ((li, ai), h))
                .collect(),
            Boundary::Lone(_) => Vec::new(),
        })
    };
    // The step reaches less than half the way, along the surface, to the
    // rest of the boundary, so it never crosses it: to the other arcs, and
    // to the arc's own stretches away from its middle (the far side of a
    // loop that is a single closed arc).
    let at = surface.eval(mid.x, mid.y);
    // Off the arc at right angles on the surface, not in the parameters,
    // which may stretch one way far more than the other: the parameter
    // direction whose image is the surface's normal crossed with the
    // arc's tangent, by the first fundamental form, on the piece's side.
    // Where the form degenerates (a pole) the parameters' own right angle
    // stands in.
    let tangent = at.du * t.x + at.dv * t.y;
    let across = at.du.cross(at.dv).cross(tangent);
    let (e, f, h) = (at.du.dot(at.du), at.du.dot(at.dv), at.dv.dot(at.dv));
    let det = e * h - f * f;
    let (bu, bv) = (at.du.dot(across), at.dv.dot(across));
    let mut off = if det > 1e-12 * e * h {
        Vector2::new((h * bu - f * bv) / det, (e * bv - f * bu) / det)
    } else {
        left
    };
    let side = |w: Vector2| t.x * w.y - t.y * w.x;
    if side(off) * side(left) < 0.0 {
        off = -off;
    }
    let speed = (at.du * off.x + at.dv * off.y).length();
    let own = &table.edges[g];
    let [i0, i1] = own.interval;
    let along = |k: i32| own.curve.point(i0 + (i1 - i0) * f64::from(k) / 16.0);
    let length: f64 = (0..16).map(|k| along(k).distance(along(k + 1))).sum();
    // Of sixteen parts along the edge, which the arc may run back along.
    let own_part = 16.0
        * if s == Sense::Forward {
            part
        } else {
            1.0 - part
        };
    let ends = (0..=16)
        .filter(|&k| (f64::from(k) - own_part).abs() >= 4.0)
        .map(|k| along(k).distance(at.point))
        .fold(f64::INFINITY, f64::min);
    // The arc's own edge may bound the piece again from its other side (a
    // torus band cut along one circle): no step off one side reaches it.
    let room = boundary()
        .filter(|&(w, h)| w != place && h != g)
        .map(|(_, h)| from(h, at.point))
        .fold(ends, f64::min);
    let step = (length * [1e-2, 1e-3, 1e-4, 3e-3][attempt.min(3)]).min(room * 0.5);
    let mut delta = step / speed;
    if !delta.is_finite() || delta <= 0.0 {
        return None;
    }
    // Nor may it cross the arc's own far side beside its middle: a long
    // thin oval, or the hairpin a plane cuts from a slender cone, is
    // narrower than a hundredth of its length, and a step over it landed
    // outside and spoke for the inside (#2355). Halving the step, some
    // point of it comes nearer to the far side than half as far as it has
    // gone, for a far side a third under to a half past it; a quarter of
    // the way to the nearest such point stays short of the middle.
    if !matches!(own.curve, Curve::Line(_) | Curve::Circle(_)) {
        let mut near = None;
        let mut k = 1.0;
        while step * k > LINEAR_RESOLUTION {
            let w = mid + off * (delta * k);
            let x = surface.point(w.x, w.y);
            if from(g, x) < 0.5 * x.distance(at.point) {
                near = Some(k);
            }
            k *= 0.5;
        }
        if let Some(k) = near {
            delta *= k / 4.0;
        }
    }
    let q = mid + off * delta;
    let point = surface.point(q.x, q.y);
    // Nothing of the piece's boundary may come nearer than half the step.
    let moved = point.distance(at.point);
    if boundary().any(|(_, h)| from(h, point) < moved * 0.5) {
        return None;
    }
    Some((point, q))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boolean::table::build;
    use crate::geom::{Rigid, Surface, Vector3};
    use crate::name::OpKey;
    use crate::primitive;
    use crate::split::split_all;

    fn at(x: f64, y: f64, z: f64) -> Rigid {
        Rigid::translation(Vector3::new(x, y, z))
    }

    /// Every piece of operand `op` on a surface passing `test`, with its
    /// class against the other operand of two.
    fn classes(ops: &[Body], op: usize, test: impl Fn(&Surface) -> bool) -> Vec<Class> {
        let m = Meter::free(); // unmetered: a test
        let t = build(ops, &m).unwrap();
        let pieces = split_all(ops, &t, &m).unwrap();
        let c = classify(ops, &t, &pieces, &m).unwrap();
        let mut out: Vec<Class> = pieces
            .iter()
            .zip(&c)
            .filter(|(p, _)| {
                let b = &ops[p.face.op];
                p.face.op == op && test(&b.surfaces[b.faces[p.face.face].surface])
            })
            .map(|(_, c)| c[1 - op].unwrap())
            .collect();
        out.sort_by_key(|c| format!("{c:?}"));
        out
    }

    #[test]
    fn a_rod_through_a_plate() {
        let plate = primitive::block(OpKey(1), 4.0, 4.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let rod = primitive::cylinder(OpKey(2), 0.5, 3.0, &at(2.0, 2.0, -1.0))
            .unwrap()
            .0;
        let ops = [plate, rod];
        let planes = |s: &Surface| matches!(s, Surface::Plane(_));
        // The plate's top and bottom: a disc in the rod, the rest out; its
        // four sides out.
        let got = classes(&ops, 0, planes);
        assert_eq!(got.iter().filter(|&&c| c == Class::In).count(), 2);
        assert_eq!(got.iter().filter(|&&c| c == Class::Out).count(), 6);
        // The rod's side: the band in the plate, the two outside; its caps
        // out.
        let side = classes(&ops, 1, |s| matches!(s, Surface::Cylinder(_)));
        assert_eq!(side, [Class::In, Class::Out, Class::Out]);
        assert_eq!(classes(&ops, 1, planes), [Class::Out, Class::Out]);
    }

    #[test]
    fn flush_faces_are_on() {
        // B on A's top, half over its edge: B's bottom lies partly on A's
        // top, facing the other way; A's top partly under B.
        let a = primitive::block(OpKey(1), 2.0, 2.0, 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let b = primitive::block(OpKey(2), 2.0, 2.0, 1.0, &at(1.0, 0.0, 1.0))
            .unwrap()
            .0;
        let ops = [a, b];
        let top = |s: &Surface| {
            matches!(s, Surface::Plane(_))
                && s.distance(crate::geom::Point3::new(0.0, 0.0, 1.0)) < 1e-12
                && s.frame().unwrap().z().get().z.abs() > 0.5
        };
        let mut got = classes(&ops, 0, top);
        got.sort_by_key(|c| format!("{c:?}"));
        assert_eq!(got, [Class::On { same: false }, Class::Out]);
        let got = classes(&ops, 1, top);
        assert_eq!(got, [Class::On { same: false }, Class::Out]);
        // Side by side, flush tops: on with the same normal.
        let c = primitive::block(OpKey(3), 2.0, 2.0, 1.0, &at(1.0, 1.0, 0.0))
            .unwrap()
            .0;
        let ops = [ops[0].clone(), c];
        let got = classes(&ops, 0, top);
        assert_eq!(got, [Class::On { same: true }, Class::Out]);
    }

    #[test]
    fn a_sphere_inside_a_block() {
        let block = primitive::block(OpKey(1), 4.0, 4.0, 4.0, &at(-2.0, -2.0, -2.0))
            .unwrap()
            .0;
        let sphere = primitive::sphere(OpKey(2), 1.0, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let ops = [block, sphere];
        assert_eq!(classes(&ops, 1, |_| true), [Class::In]);
        let all = classes(&ops, 0, |_| true);
        assert_eq!(all.len(), 6);
        assert!(all.iter().all(|&c| c == Class::Out));
    }
}
