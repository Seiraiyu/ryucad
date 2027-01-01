//! Booleans: unite, subtract and intersect solid bodies; trim sheets by
//! solids; divide solids and sheets by sheets.
//!
//! [`boolean`] combines a target body with any number of tool bodies, each
//! placed by a rigid motion, in one pass (design 32): every tool is moved
//! into place ([`place`]); a spline face's flat span lying on another
//! operand's face is split off ([`flat`], #585); the operands' faces are
//! paired by a broad phase and intersected, and every place where they
//! meet, and every edge they cut, goes into one table ([`table`]), so
//! neighbouring faces can't disagree; each face is split in its parameter
//! plane into pieces ([`crate::split`]); pieces are classified against the
//! other operands by certified ray casts ([`classify`]); the operation
//! keeps some of them, some reversed ([`select`]); the kept pieces are
//! built into a new body through Euler operators ([`build`]); and what is
//! left redundant (faces either side of an edge on one surface, vertices
//! between two edges on one curve) is merged ([`merge`]). The result's
//! entities are named from the caller's keys and from which faces cut
//! which, and the journal says what happened to every operand's
//! ([`names`]).
//!
//! Faces on any surface take part: analytic ones, pipes, NURBS, swept
//! surfaces and sweeps along paths. Coincident and tangent contact are
//! handled by explicit rules; whatever stays uncertain is refused with
//! [`BooleanError::Uncertain`], never guessed, and a pair of surfaces no
//! intersector takes with [`BooleanError::Unsupported`].

pub(crate) mod build;
pub(crate) mod classify;
mod corner;
mod divide;
pub(crate) mod flat;
#[cfg(test)]
mod glue_tests;
mod merge;
mod names;
mod place;
mod places;
mod select;
#[cfg(test)]
mod sheet_tests;
pub(crate) mod table;
#[cfg(test)]
mod unsampled_tests;

pub use crate::name::ToolKey;
pub(crate) use divide::divide_in;
pub use divide::{Divided, Sides, divide, divide_sides_with, divide_with};

use crate::geom::{Point3, Rigid, Surface};
use crate::name::Derive;
use crate::name::{Journal, Name, OpKey};
use crate::topo::{Body, BodyKind, EdgeId, FaceId, VertexId};
use crate::work::{Meter, Work};
use crate::{BooleanError, Error, TopologyError};
use std::collections::{BTreeMap, BTreeSet};

/// What a boolean does with its target `A` and the union `T` of its tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooleanOp {
    /// `A ∪ T`.
    Unite,
    /// `A − T`.
    Subtract,
    /// `A ∩ T`.
    Intersect,
}

/// A tool of a boolean: a body moved into place by `place`, keyed by the
/// caller. One body may be placed as several tools.
#[derive(Clone, Copy, Debug)]
pub struct Tool<'a> {
    pub key: ToolKey,
    pub body: &'a Body,
    pub place: Rigid,
}

/// Combines `target` with `tools` by `op`: a new body (the inputs are
/// untouched) and the journal of what happened to names. Results are
/// regularized, so leftovers of no thickness vanish; they may have
/// several lumps, cavities, or nothing at all.
///
/// The tools must be solids and the target a solid or a sheet, each
/// passing [`crate::check::check`] (debug builds assert it). A sheet
/// target is trimmed (plan 12.D): `Intersect` keeps its pieces inside
/// the tools' union, or lying on their faces, `Subtract` the rest, and
/// the result is a sheet whose cut edges are laminar. Fails with [`Error::InvalidBoolean`] for duplicate
/// tool keys, a tool placed outside the size box, faces on surfaces no
/// intersector takes, a result that would be non-manifold, a result whose
/// tolerances would pass the cap, or anything that stays uncertain. A
/// sheet as a tool is `NotASolid` (a sheet divides: see [`divide`]), as
/// is `Unite` of a sheet target, which would be a general body.
pub fn boolean(
    key: OpKey,
    op: BooleanOp,
    target: &Body,
    tools: &[Tool],
) -> Result<(Body, Journal), Error> {
    boolean_with(key, op, target, tools, &Work::unlimited())
}

/// [`boolean`] under `work`: refused with `Cancelled` or
/// `BudgetExceeded` when it stops, building nothing.
pub fn boolean_with(
    key: OpKey,
    op: BooleanOp,
    target: &Body,
    tools: &[Tool],
    work: &Work,
) -> Result<(Body, Journal), Error> {
    crate::work::run(work, |m| boolean_in(key, op, target, tools, m))
}

/// The union of a file's solids (ryustep's, plan 14.C) under `work`:
/// [`boolean_with`]'s `Unite`, each pair of faces met under the union
/// scope's cap. A pair whose trace can't settle (a coil's spline face
/// against a lead's cylinder, #550: 23.5M units) is refused `Uncertain`
/// in bounded units on every machine, where the trace's own cap would
/// let it run 25 s and more. A union no pair of which reaches the cap is
/// [`boolean_with`]'s, bit for bit.
pub fn unite_solids_with(
    key: OpKey,
    target: &Body,
    tools: &[Tool],
    work: &Work,
) -> Result<(Body, Journal), Error> {
    crate::work::run(work, |m| {
        boolean_scoped_in(
            key,
            BooleanOp::Unite,
            target,
            tools,
            Some(crate::work::Scope::Union),
            &[],
            m,
        )
    })
}

/// [`boolean`]'s unite of `target` and `tools` with `glue`, faces of the
/// target and of an unplaced tool that coincide (a bead's sweep's end
/// face and its round cap's half faces): the faces either side of their
/// shared edges, tangent there, are met along those edges as known
/// seams instead of traced (ryukei 37, design 1739, #1541). A hint only:
/// what isn't certified is traced as [`boolean`] traces it, and with no
/// glue it is [`boolean`]'s unite.
pub(crate) fn unite_glued(
    key: OpKey,
    target: &Body,
    tools: &[Tool],
    glue: &[crate::intersect::Glue],
) -> Result<(Body, Journal), Error> {
    unite_glued_with(key, target, tools, glue, &Work::unlimited())
}

/// [`unite_glued`] under `work`.
pub(crate) fn unite_glued_with(
    key: OpKey,
    target: &Body,
    tools: &[Tool],
    glue: &[crate::intersect::Glue],
    work: &Work,
) -> Result<(Body, Journal), Error> {
    crate::work::run(work, |m| {
        boolean_scoped_in(key, BooleanOp::Unite, target, tools, None, glue, m)
    })
}

/// [`boolean`] charging `m`, for operations made of booleans (shells).
pub(crate) fn boolean_in(
    key: OpKey,
    op: BooleanOp,
    target: &Body,
    tools: &[Tool],
    m: &Meter,
) -> Result<(Body, Journal), Error> {
    boolean_scoped_in(key, op, target, tools, None, &[], m)
}

/// [`boolean_in`], each face pair of the table met under `pair`'s cap
/// when given ([`unite_solids_with`]).
fn boolean_scoped_in(
    key: OpKey,
    op: BooleanOp,
    target: &Body,
    tools: &[Tool],
    pair: Option<crate::work::Scope>,
    glue: &[crate::intersect::Glue],
    m: &Meter,
) -> Result<(Body, Journal), Error> {
    // Under the neutral key, every operand on names that depend on its
    // arrays alone, named as `key` names it (ryukei 31.C, #1711).
    use crate::name::neutral;
    let rename = |b: &Body, op: u32| -> Result<(Body, BTreeMap<Name, Name>), Error> {
        let to = neutral::index_names_of(b, op);
        let nb = b
            .renamed(|n| to.get(&n).copied().unwrap_or(n))
            .ok_or(Error::Topology(TopologyError::Inconsistent))?;
        Ok((nb, to))
    };
    let mut from: BTreeMap<Name, Name> = BTreeMap::new();
    let (nt, to) = rename(target, 0)?;
    from.extend(to.iter().map(|(o, n)| (*n, *o)));
    let mut bodies = Vec::with_capacity(tools.len());
    for (i, t) in tools.iter().enumerate() {
        let (nb, to) = rename(t.body, i as u32 + 1)?;
        from.extend(to.iter().map(|(o, n)| (*n, *o)));
        bodies.push(nb);
    }
    let ntools: Vec<Tool> = tools
        .iter()
        .zip(&bodies)
        .map(|(t, b)| Tool {
            key: t.key,
            body: b,
            place: t.place,
        })
        .collect();
    let nk = neutral::boolean_key();
    let inputs: Vec<&Body> = std::iter::once(&nt).chain(&bodies).collect();
    neutral::wrapped_from(
        key,
        nk,
        &from,
        &inputs,
        || boolean_neutral_in(nk, op, &nt, &ntools, pair, glue, m).map(|(b, j)| (b, j, ())),
        |(), _| (),
    )
    .map(|(b, j, ())| (b, splits_in_name_order(&j)))
}

/// `journal` with each split's children in name order, as the boolean
/// makes them: under its neutral key it makes them in neutral names'
/// order, which renaming back keeps (ryukei 31.C).
fn splits_in_name_order(journal: &Journal) -> Journal {
    let mut out = Journal::new();
    for e in journal.events() {
        out.push(match e {
            crate::name::Event::Split { parent, children } => {
                let mut children = children.clone();
                children.sort();
                crate::name::Event::Split {
                    parent: *parent,
                    children,
                }
            }
            e => e.clone(),
        });
    }
    out
}

/// [`boolean_scoped_in`]'s work, on neutral names under the neutral key.
///
/// A boolean refused as uncertain, at a cone's tip or not manifold is looked at again with
/// the rules kept for that ([`Meter::may_look_again`]), where one of them
/// would have answered: so what the first look builds is what it always
/// built, and only a refusal can change. Where the second look gives no
/// [`usable`] body the first look's refusal stands (#2337).
fn boolean_neutral_in(
    key: OpKey,
    op: BooleanOp,
    target: &Body,
    tools: &[Tool],
    pair: Option<crate::work::Scope>,
    glue: &[crate::intersect::Glue],
    m: &Meter,
) -> Result<(Body, Journal), Error> {
    let look = || boolean_look_in(key, op, target, tools, pair, glue, m);
    let (first, more) = m.noting(look);
    let refused = matches!(
        first,
        Err(Error::InvalidBoolean(
            BooleanError::Uncertain { .. }
                | BooleanError::NonManifold { .. }
                | BooleanError::AtConeTip { .. }
        ))
    );
    if !(refused && more) || m.in_first_build() || m.poll().is_err() {
        return first;
    }
    match m.second_look(look) {
        Ok((body, journal)) if usable(&body, m) => Ok((body, journal)),
        _ => first,
    }
}

/// Whether a second look's body is one to give in place of a refusal: it
/// passes the whole check, no edge of it runs back along itself, and every
/// face of it meshes. A corner a few tolerances off a cone's tip can leave
/// the cone's loop no region of the parameter plane, which only the mesh
/// tells (#2337).
fn usable(body: &Body, m: &Meter) -> bool {
    if !crate::check::check(body).is_empty() || body.edges().any(|e| runs_back(body, e)) {
        return false;
    }
    let bbox = body
        .faces()
        .map(|f| crate::intersect::face_box(body, f))
        .reduce(|a, b| a.union(&b));
    // Nothing left, as where a box covers a cone.
    let Some(bbox) = bbox else { return true };
    let chord = (bbox.max() - bbox.min()).length() * 1e-3;
    let params = crate::mesh::MeshParams::new(chord.max(10.0 * crate::tol::LINEAR_RESOLUTION), 0.5);
    crate::mesh::tessellate_in(body, &params, m).is_ok_and(|mesh| mesh.faults.is_empty())
}

/// Whether a fitted edge runs back along itself somewhere on its own stretch
/// of its curve, within resolution, where no other check sees it (#2583).
/// Where two faces cross, their edge runs one way along the cross product
/// of their normals all along. A curve fitted as its traced points step
/// ([`crate::intersect`]'s `Way::Steps`, #2727) can have a traced point's
/// tangent turned about, which its knots show; eight places a span are
/// asked. Nothing is told within a millionth of the faces touching, nor at a
/// pole.
fn runs_back(body: &Body, e: EdgeId) -> bool {
    let edge = &body.edges[e];
    let crate::geom::Curve::Nurbs(c) = &body.curves[edge.curve] else {
        return false;
    };
    let faces: Vec<FaceId> = body
        .edge_fins(e)
        .map(|f| body.loops[body.fins[f].loop_].face)
        .collect();
    let [one, other] = faces[..] else {
        return false;
    };
    let normal = |f: FaceId, p: crate::geom::Point3| {
        let s = &body.surfaces[body.faces[f].surface];
        let (u, v) = s.project(p).param;
        s.normal(u, v).map(|n| n.get())
    };
    let [t0, t1] = edge.interval;
    let turns = c.period().map_or(vec![0.0], |p| vec![-p, 0.0, p]);
    let mut knots = vec![t0, t1];
    for k in c.knots().flat() {
        knots.extend(turns.iter().map(|t| k + t).filter(|&k| k > t0 && k < t1));
    }
    knots.sort_by(f64::total_cmp);
    knots.dedup();
    let mut way = None;
    knots.windows(2).any(|w| {
        (0..=8).any(|k| {
            let at = c.eval(w[0] + (w[1] - w[0]) * f64::from(k) / 8.0);
            let (Some(a), Some(b)) = (normal(one, at.point), normal(other, at.point)) else {
                return false;
            };
            let along = a.cross(b).dot(at.d1);
            if along.abs() <= 1e-6 * at.d1.length() {
                return false;
            }
            *way.get_or_insert(along > 0.0) != (along > 0.0)
        })
    })
}

/// One look of [`boolean_neutral_in`]'s.
fn boolean_look_in(
    key: OpKey,
    op: BooleanOp,
    target: &Body,
    tools: &[Tool],
    pair: Option<crate::work::Scope>,
    glue: &[crate::intersect::Glue],
    m: &Meter,
) -> Result<(Body, Journal), Error> {
    // A sheet is trimmed by solids (plan 12.D); a sheet as a tool divides
    // ([`divide`]), and a sheet united with a solid would be a general
    // body.
    for t in tools {
        t.body.require_solid("boolean")?;
    }
    let sheet = target.kind() == BodyKind::Sheet;
    if sheet && op == BooleanOp::Unite {
        return Err(Error::NotASolid {
            op: "boolean unite",
        });
    }
    let mut keys = BTreeSet::new();
    for t in tools {
        if !keys.insert(t.key) {
            return Err(BooleanError::DuplicateToolKey { key: t.key }.into());
        }
    }
    if cfg!(debug_assertions) {
        for b in core::iter::once(target).chain(tools.iter().map(|t| t.body)) {
            // A cancel stops the checks too; `run` says it was one.
            if m.poll().is_err() {
                return Err(Error::Cancelled);
            }
            let faults = crate::check::check(b);
            assert!(
                faults.is_empty(),
                "a boolean's input is invalid: {faults:?}"
            );
        }
    }
    let ops = place::operands(target, tools)?;
    // Flat spans of splines lying on another operand's face split off
    // (design 551, #585); operands without the case are as they were.
    let (ops, split) = flat::split_operands(ops, key);
    let named = |f: Fail| error(&ops, f);
    // A glue names faces of unplaced, unsplit operands: placing or
    // splitting would move or renumber them. A glue that fails is no
    // seam: the pairs are traced (ryukei 37).
    let unplaced = |g: &crate::intersect::Glue| {
        g.tool >= 1
            && tools
                .get(g.tool - 1)
                .is_some_and(|t| t.place == Rigid::IDENTITY)
    };
    let glue: Vec<crate::intersect::Glue> = if split.is_empty() {
        glue.iter().filter(|g| unplaced(g)).cloned().collect()
    } else {
        Vec::new()
    };
    let glued = if glue.is_empty() {
        None
    } else {
        crate::intersect::glued_seams(&ops, &glue, m).ok()
    };
    let table = table::build_capped(&ops, table::Scope::Operands, pair, None, glued.as_ref(), m)
        .map_err(named)?;
    let pieces = crate::split::split_all(&ops, &table, m).map_err(named)?;
    let (kept, built) = if sheet {
        // Only the sheet's pieces are kept, by their class against the
        // tools: no ray is cast into the sheet.
        let classes =
            classify::classify_with(&ops, &table, &pieces, &|op, _| op == 0, m).map_err(named)?;
        if let Some(f) = classify::contradicted(
            &ops,
            &table,
            &pieces,
            &classes,
            &|of, c| select::kept_sheet(op, of, c),
            m,
        ) {
            return Err(named(f));
        }
        let kept = select::select_sheet(op, &pieces, &classes);
        let built = build::build_sheet(&ops, &table, &kept, key).map_err(named)?;
        (kept, built)
    } else {
        let classes = classify::classify(&ops, &table, &pieces, m).map_err(named)?;
        if let Some(f) = classify::contradicted(
            &ops,
            &table,
            &pieces,
            &classes,
            &|of, c| select::kept(op, of, c),
            m,
        ) {
            return Err(named(f));
        }
        let kept = select::select(op, &pieces, &classes);
        let kept = build::enclosing_something(&ops, &table, kept);
        let built = build::build(&ops, &table, &kept, key, m).map_err(named)?;
        (kept, built)
    };
    let (mut body, sources) = merged(key, &ops, &table, &kept, built, m).map_err(named)?;
    let tool_keys: Vec<ToolKey> = tools.iter().map(|t| t.key).collect();
    let mut journal = split;
    journal.append(names::name(
        key,
        &ops,
        &tool_keys,
        &table,
        (&pieces, &kept),
        &mut body,
        &sources,
        None,
    ));
    // A second look's faults are its caller's to find: they are a refusal.
    if !m.in_second_look() {
        checked(&body)?;
    } else if let Some((at, needed)) = past_cap(&body) {
        return Err(BooleanError::ToleranceTooLarge { at, needed }.into());
    }
    Ok((body, journal))
}

/// A result's last checks: no tolerance past the cap, and sound
/// (asserted in debug builds; topology alone in release builds).
fn checked(body: &Body) -> Result<(), Error> {
    if let Some((at, needed)) = past_cap(body) {
        return Err(BooleanError::ToleranceTooLarge { at, needed }.into());
    }
    if cfg!(debug_assertions) {
        let faults = crate::check::check(body);
        assert!(
            faults.is_empty(),
            "a boolean's result is invalid: {faults:?}"
        );
    } else if !crate::check::check_topology(body).is_empty() {
        return Err(Error::Topology(TopologyError::Inconsistent));
    }
    Ok(())
}

/// The kept pieces built into a body, merged and named: what a boolean
/// and a self-union (design 299) do once they have selected.
pub(crate) fn assemble(
    key: OpKey,
    ops: &[Body],
    tools: &[ToolKey],
    table: &table::Table,
    (pieces, kept): (&[crate::split::Piece], &[build::Kept]),
    m: &Meter,
) -> Result<(Body, Journal), Fail> {
    let built = build::build(ops, table, kept, key, m)?;
    let (mut body, sources) = merged(key, ops, table, kept, built, m)?;
    let journal = names::name(
        key,
        ops,
        tools,
        table,
        (pieces, kept),
        &mut body,
        &sources,
        None,
    );
    Ok((body, journal))
}

/// What `build` made, with what is left redundant merged (see
/// [`merge`]): the body and where each of its entities came from.
fn merged(
    key: OpKey,
    ops: &[Body],
    table: &table::Table,
    kept: &[build::Kept],
    built: crate::layout::Built,
    m: &Meter,
) -> Result<(Body, merge::Sources), Fail> {
    let mut body = built.body;
    let mut sources = merge::Sources {
        faces: built
            .faces
            .iter()
            .enumerate()
            .map(|(k, &f)| (f, vec![k]))
            .collect(),
        edges: built.edges.iter().map(|(&g, &e)| (e, vec![g])).collect(),
        vertices: built.vertices.iter().map(|(&g, &v)| (v, g)).collect(),
    };
    // Lone vertices an operand had (a cone's apex) stay.
    let keep_lone: BTreeSet<VertexId> = built
        .vertices
        .iter()
        .filter(|(g, _)| {
            table.vertices[**g]
                .originals
                .iter()
                .any(|o| ops[o.op].vertices[o.vertex].lone.is_some())
        })
        .map(|(_, &v)| v)
        .collect();
    let (inherited, settled) = inherited(
        ops,
        table,
        kept,
        (&built.faces, &built.edges, &built.vertices),
        &body,
    );
    let mut count = 0u128;
    let mut keys = || {
        count += 1;
        OpKey(
            Name::derive(
                key,
                crate::name::Role::Boolean(crate::name::BooleanRole::Merged),
                &[Name::from_u128(u128::MAX - count)],
            )
            .to_u128(),
        )
    };
    merge::merge(
        &mut body,
        &mut sources,
        merge::Keep {
            lone: &keep_lone,
            edges: &inherited,
            vertices: &settled,
        },
        &mut keys,
        m,
    )?;
    sound_beside(ops, table, kept, &body, &sources, m)?;
    meshes_at_tips(ops, table, kept, &body, &sources, m)?;
    Ok((body, sources))
}

/// Refuses a body whose faces cross, or whose flat faces' outlines cross
/// themselves, beside the edges of a tool's cut that holds a curve the
/// samples along its section missed ([`table::Table::suspect`], #2344):
/// the steps from such a cut to a body are not always right (#2352), and a
/// result that would be wrong is `Uncertain` at the operands' faces it
/// goes wrong between. A body with no such edge is left alone, at no cost.
/// A second look's body ([`boolean_neutral_in`]) stands in for a refusal,
/// this one's perhaps, so its whole section is new: every edge of it is
/// taken for suspect.
///
/// Any other body is looked at along its cone sections only
/// ([`table::Table::on_a_cone`]), and only for flat faces beside them whose
/// outline crosses itself (#2353): a lid within its tolerance of the height
/// a side touches a cone at can still come out so from curves the samples
/// all saw.
fn sound_beside(
    ops: &[Body],
    table: &table::Table,
    kept: &[build::Kept],
    body: &Body,
    sources: &merge::Sources,
    m: &Meter,
) -> Result<(), Fail> {
    let from = |f: FaceId| kept[sources.faces[&f][0]].piece.face;
    let whole = !table.suspect.is_empty() || m.in_second_look();
    let edges = if whole {
        edges_from(sources, |g| table.watched(g, m))
    } else {
        edges_from(sources, |g| table.on_a_cone(ops, g))
    };
    // A body of broken topology is refused for that after.
    if edges.is_empty() || !crate::check::check_topology(body).is_empty() {
        return Ok(());
    }
    let fault = if whole {
        crate::check::first_fault_beside(body, &edges, m)
    } else {
        crate::check::first_outline_fault(body, &edges, m)
    };
    match fault {
        None => Ok(()),
        Some((a, b)) => Err(Fail::Uncertain(from(a), from(b))),
    }
}

/// The body's edges any part of which is a global edge `wanted` takes.
fn edges_from(sources: &merge::Sources, wanted: impl Fn(table::GeId) -> bool) -> Vec<EdgeId> {
    sources
        .edges
        .iter()
        .filter(|(_, from)| from.iter().any(|&g| wanted(g)))
        .map(|(&e, _)| e)
        .collect()
}

/// Refuses a body with a cone's face, cut by this boolean at the cone's
/// tip, that doesn't mesh at a display's quality (#2311). Such a cut was
/// refused before its rulings could be ordered at the tip, and can leave
/// the tip's vertex off the apex by more than its tolerance: every check
/// passes, but the face can't be drawn, and a picture lacks it. Only those
/// faces are meshed; a face the operand already had cut there is not
/// asked.
fn meshes_at_tips(
    ops: &[Body],
    table: &table::Table,
    kept: &[build::Kept],
    body: &Body,
    sources: &merge::Sources,
    m: &Meter,
) -> Result<(), Fail> {
    // The tip a kept piece of a cone is cut at, and the face that cuts it.
    let cut = |k: usize| -> Option<Fail> {
        let p = &kept[k].piece;
        let b = &ops[p.face.op];
        let surface = &b.surfaces[b.faces[p.face.face].surface];
        let (Surface::Cone(c), Some(f)) = (surface, surface.frame()) else {
            return None;
        };
        let tip = f.origin() + f.z().get() * c.apex_v();
        let near = |v: table::GvId| {
            table.vertices[v].point.distance(tip)
                <= crate::tol::touch_reach(crate::tol::LINEAR_RESOLUTION)
        };
        let arcs = p.loops.iter().flat_map(|l| match l {
            table::Boundary::Arcs(arcs) => arcs.as_slice(),
            table::Boundary::Lone(_) => &[],
        });
        arcs.map(|&(g, _)| &table.edges[g])
            .filter(|e| near(e.start) || near(e.end))
            .flat_map(|e| &e.members)
            .find_map(|x| match *x {
                table::Member::Stretch { pair, .. } => {
                    let (a, b) = table.pairs[pair];
                    let other = if a == p.face { b } else { a };
                    Some(Fail::AtConeTip {
                        cone: p.face,
                        other,
                        at: tip,
                    })
                }
                table::Member::Edge(_) => None,
            })
    };
    let faces: Vec<(FaceId, Fail)> = sources
        .faces
        .iter()
        .filter_map(|(&f, ks)| Some((f, ks.iter().find_map(|&k| cut(k))?)))
        .collect();
    if faces.is_empty() {
        return Ok(());
    }
    let Some(bbox) = body
        .faces()
        .map(|f| crate::intersect::face_box(body, f))
        .reduce(|a, b| a.union(&b))
    else {
        return Ok(());
    };
    // ryucad's normal quality: a two-thousandth of the diagonal, 15°.
    let chord = (bbox.max() - bbox.min()).length() * 5e-4;
    let params = crate::mesh::MeshParams::new(
        chord.max(10.0 * crate::tol::LINEAR_RESOLUTION),
        core::f64::consts::PI / 12.0,
    );
    let ids: Vec<FaceId> = faces.iter().map(|f| f.0).collect();
    let meshed = match crate::mesh::faces_mesh_in(body, &ids, &params, m) {
        Ok(ok) => ok,
        // `work::run` reports a cancel or a spent budget. A face of more
        // triangles than a display takes isn't one that can't be meshed
        // (holes by the thousand ask for as many), and the display says so.
        Err(Error::Cancelled | Error::MeshTooLarge { .. }) => return Ok(()),
        Err(_) => vec![false; ids.len()],
    };
    match faces.into_iter().zip(meshed).find(|(_, ok)| !ok) {
        Some(((_, f), _)) => Err(f),
        None => Ok(()),
    }
}

/// The entity whose tolerance is furthest past the cap, if any is
/// (the least name among equals).
pub(crate) fn past_cap(body: &Body) -> Option<(Name, f64)> {
    let cap = crate::tol::TOLERANCE_CAP;
    body.edges()
        .map(|e| (body.edges[e].name, body.edges[e].tolerance.get()))
        .chain(
            body.vertices()
                .map(|v| (body.vertices[v].name, body.vertices[v].tolerance.get())),
        )
        .filter(|&(_, t)| t > cap)
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
}

/// What an operand had and the boolean left as it was, which merging
/// must leave too (issue #204): the result's edges that are (pieces of)
/// an operand's edge between two of its faces, with pieces of those very
/// faces either side, and the result's vertices that are an operand's
/// vertex between exactly two of its edges. A body read from a file may
/// hold faces on one surface either side of an edge, or edges on one
/// curve either side of a vertex; joining them would rename faces and
/// edges far from where the operands meet. What the boolean made (an
/// edge where faces of different operands meet, a stretch, a face
/// split by a tool) still merges.
fn inherited(
    ops: &[Body],
    table: &table::Table,
    kept: &[build::Kept],
    (faces, edges, vertices): (
        &[FaceId],
        &BTreeMap<table::GeId, EdgeId>,
        &BTreeMap<table::GvId, VertexId>,
    ),
    body: &Body,
) -> (BTreeSet<EdgeId>, BTreeSet<VertexId>) {
    let piece_of: BTreeMap<FaceId, FaceRef> = faces
        .iter()
        .enumerate()
        .map(|(k, &f)| (f, kept[k].piece.face))
        .collect();
    let faces_of = |b: &Body, e: EdgeId| -> Vec<FaceId> {
        b.edge_fins(e)
            .map(|fin| b.loops[b.fins[fin].loop_].face)
            .collect()
    };
    let edges = edges
        .iter()
        .filter(|&(&g, &e)| {
            let sides: Vec<FaceRef> = faces_of(body, e).iter().map(|f| piece_of[f]).collect();
            let [a, b] = sides[..] else { return false };
            a.op == b.op
                && a.face != b.face
                && table.edges[g].members.iter().any(|m| match *m {
                    table::Member::Edge(r) if r.op == a.op => {
                        let had: BTreeSet<FaceId> =
                            faces_of(&ops[r.op], r.edge).into_iter().collect();
                        had == BTreeSet::from([a.face, b.face])
                    }
                    _ => false,
                })
        })
        .map(|(_, &e)| e)
        .collect();
    let vertices = vertices
        .iter()
        .filter(|&(&g, _)| {
            table.vertices[g]
                .originals
                .iter()
                .any(|o| ops[o.op].vertex_edges(o.vertex).len() == 2)
        })
        .map(|(_, &v)| v)
        .collect();
    (edges, vertices)
}

/// The error for a failure, naming the operands' faces.
fn error(ops: &[Body], f: Fail) -> Error {
    let name = |r: FaceRef| ops[r.op].faces[r.face].name;
    match f {
        Fail::Unsupported(a, b) => BooleanError::Unsupported {
            a: name(a),
            b: name(b),
        }
        .into(),
        Fail::Uncertain(a, b) => BooleanError::Uncertain {
            a: name(a),
            b: name(b),
        }
        .into(),
        Fail::AtConeTip { cone, other, at } => BooleanError::AtConeTip {
            cone: name(cone),
            other: name(other),
            at,
        }
        .into(),
        Fail::NonManifold { at, faces } => BooleanError::NonManifold {
            at,
            faces: faces.into_iter().map(name).collect::<Vec<Name>>(),
        }
        .into(),
        Fail::Inconsistent => Error::Topology(TopologyError::Inconsistent),
    }
}

/// A face of one of a boolean's operands: operand 0 is the target, then
/// the tools in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct FaceRef {
    pub(crate) op: usize,
    pub(crate) face: FaceId,
}

/// An edge of an operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct EdgeRef {
    pub(crate) op: usize,
    pub(crate) edge: EdgeId,
}

/// A vertex of an operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct VertexRef {
    pub(crate) op: usize,
    pub(crate) vertex: VertexId,
}

/// Why the pipeline stopped, by the operands' faces; the boolean names
/// them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fail {
    /// Two faces that may meet on surfaces no intersector takes.
    Unsupported(FaceRef, FaceRef),
    /// An intersection, ordering or classification that stayed uncertain.
    Uncertain(FaceRef, FaceRef),
    /// A cone's face cut at the cone's tip `at` by `other`, which leaves a
    /// face that doesn't mesh.
    AtConeTip {
        cone: FaceRef,
        other: FaceRef,
        at: Point3,
    },
    /// Kept faces that would meet at an edge or a point only.
    NonManifold { at: Point3, faces: Vec<FaceRef> },
    /// The kept pieces could not be built into a body: a kernel bug.
    Inconsistent,
}

/// The largest tolerance on a face's boundary, at least resolution.
pub(crate) fn face_tolerance(body: &Body, f: FaceId) -> f64 {
    let mut t = crate::tol::LINEAR_RESOLUTION;
    for l in body.face_loops(f) {
        if let Some(v) = body.loops[l].vertex {
            t = t.max(body.vertices[v].tolerance.get());
        }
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

#[cfg(test)]
mod wrap_tests {
    use super::*;
    use crate::codec::{encode_body, encode_journal};
    use crate::geom::Vector3;

    /// A boolean under its neutral key gives the caller's run bit for
    /// bit, recipes and journal included (ryukei 31.C): a block less a
    /// cylinder, through the wrap and straight through under the caller's
    /// key.
    #[test]
    fn a_wrapped_boolean_is_the_direct_run() {
        let (a, _) = crate::primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let (c, _) = crate::primitive::cylinder(
            OpKey(2),
            0.3,
            2.0,
            &Rigid::translation(Vector3::new(0.5, 0.5, -0.5)),
        )
        .unwrap();
        let tools = [Tool {
            key: ToolKey(1),
            body: &c,
            place: Rigid::IDENTITY,
        }];
        let (wb, wj) = boolean(OpKey(3), BooleanOp::Subtract, &a, &tools).unwrap();
        let (db, dj) = crate::work::run(&Work::unlimited(), |m| {
            boolean_neutral_in(OpKey(3), BooleanOp::Subtract, &a, &tools, None, &[], m)
        })
        .unwrap();
        assert_eq!(encode_journal(&wj), encode_journal(&dj));
        assert_eq!(encode_body(&wb), encode_body(&db));
    }
}

#[cfg(test)]
mod back_tests {
    use super::*;
    use crate::geom::{Curve, KnotVector, NurbsCurve, Vector3};

    /// A curve through 17 points of `c`'s stretch along their tangents, as
    /// a fit's Hermite pieces are, the tangent at `flipped` turned about.
    fn refitted(c: &NurbsCurve, [t0, t1]: [f64; 2], flipped: Option<usize>) -> NurbsCurve {
        let n = 16;
        let step = (t1 - t0) / f64::from(n);
        let at = |k: i32| c.eval(t0 + step * f64::from(k));
        let tangent = |k: i32| {
            let way = if flipped == Some(k as usize) {
                -1.0
            } else {
                1.0
            };
            at(k).d1 * (way * step / 3.0)
        };
        let mut points = vec![at(0).point];
        for k in 0..n {
            points.push(at(k).point + tangent(k));
            points.push(at(k + 1).point - tangent(k + 1));
            points.push(at(k + 1).point);
        }
        let knots: Vec<f64> = (0..=n).map(|k| t0 + step * f64::from(k)).collect();
        let mut mults = vec![3; knots.len()];
        mults[0] = 4;
        mults[n as usize] = 4;
        let knots = KnotVector::clamped(3, &knots, &mults).unwrap();
        NurbsCurve::new(knots, points, None).unwrap()
    }

    /// A second look's body is refused where an edge runs back along itself,
    /// which neither the check nor the mesh need tell (#2727): a cylinder
    /// bored across, its oval drawn again through its own points, and then
    /// with one point's tangent turned about.
    #[test]
    fn an_edge_that_runs_back_is_told() {
        let (a, _) = crate::primitive::cylinder(OpKey(1), 0.01, 0.04, &Rigid::IDENTITY).unwrap();
        let across = crate::geom::Frame::new(
            crate::geom::Point3::new(0.0, 0.0, 0.02),
            Vector3::new(1.0, 0.2, 0.4),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap();
        let (b, _) =
            crate::primitive::cylinder(OpKey(2), 0.004, 0.03, &Rigid::from_frame(&across)).unwrap();
        let tool = Tool {
            key: ToolKey(1),
            body: &b,
            place: Rigid::IDENTITY,
        };
        let (body, _) = boolean(OpKey(3), BooleanOp::Subtract, &a, &[tool]).unwrap();
        let ovals: Vec<(EdgeId, NurbsCurve)> = body
            .edges()
            .filter_map(|e| match &body.curves[body.edges[e].curve] {
                Curve::Nurbs(c) => Some((e, NurbsCurve::clone(c))),
                _ => None,
            })
            .collect();
        assert!(!ovals.is_empty());
        for (e, c) in ovals {
            assert!(!runs_back(&body, e));
            let (curve, interval) = (body.edges[e].curve, body.edges[e].interval);
            for flipped in [None, Some(1), Some(7), Some(15)] {
                let mut drawn = body.clone();
                drawn.curves[curve] = Curve::Nurbs(refitted(&c, interval, flipped).into());
                assert_eq!(runs_back(&drawn, e), flipped.is_some(), "{flipped:?}");
            }
        }
    }
}
