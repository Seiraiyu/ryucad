//! Naming a blend's entities, and the journal.
//!
//! Names come only from the blend's key and the names of the entities
//! the blend replaces or lies between, never from the order things were
//! built in (design 43):
//!
//! - a blend face from the blended edges it replaces, sorted, so resizing
//!   a blend renames nothing;
//! - a rail from its blend face and the face it rolls on, an end edge
//!   from its blend face, the end face and the vertex the blend took away
//!   there, a section from the two faces either side, sorted: two blend
//!   faces, or a blend face and a corner face; where two sections lie
//!   between the same two blend faces (a closed chain of two), each also
//!   from the vertex the blend took away there (#723);
//! - a corner face from the vertex it took away and the faces it touches,
//!   sorted;
//! - every vertex on a blend face from the edges meeting there, sorted;
//! - faces the blend trims and edges it shortens keep their names.
//!
//! The journal gives each blended edge, and each vertex the blend took
//! away, as [`Event::Replaced`] by the blend faces now where it was; the
//! new edges and vertices as `Created`; the faces and edges the blend
//! changed as `Modified`.

use super::build::Made;
use crate::name::{BlendRole, Event, Journal, Name, OpKey, Role};
use crate::topo::{Body, EntityId, FaceId, FinId, VertexId};
use std::collections::{BTreeMap, BTreeSet};

/// Names what the rebuild made and returns the journal.
pub(crate) fn name(body: &mut Body, key: OpKey, made: &Made) -> Journal {
    let role = |r: BlendRole| Role::Blend(r);
    let face_of = |b: &Body, f: FinId| b.loops[b.fins[f].loop_].face;
    let mut created: BTreeSet<Name> = BTreeSet::new();
    let mut modified: BTreeSet<EntityId> = made.modified.clone();
    // Edges operators renamed that keep their identity.
    for &(entity, old) in &made.keep {
        if body.name_of(entity).is_some() {
            body.rename(entity, old);
        }
    }
    // Blend faces.
    let mut faces: Vec<Name> = Vec::with_capacity(made.segments.len());
    for s in &made.segments {
        let mut parents = s.edges.clone();
        parents.sort();
        let n = body.derive_name_sorted(
            "blend",
            key,
            role(BlendRole::Face),
            &parents,
            0..parents.len(),
        );
        body.rename(EntityId::Face(s.face), n);
        faces.push(n);
    }
    // Corner faces, and the sections between them and the blend faces.
    let mut corner_faces: Vec<Name> = Vec::with_capacity(made.corners.len());
    for c in &made.corners {
        let mut parents = vec![c.vertex];
        parents.extend(&c.faces);
        let n = body.derive_name_sorted(
            "blend",
            key,
            role(BlendRole::Corner),
            &parents,
            1..parents.len(),
        );
        body.rename(EntityId::Face(c.face), n);
        corner_faces.push(n);
    }
    let segment_of = |edge: Name| -> usize {
        made.segments
            .iter()
            .position(|s| s.edges.contains(&edge))
            .expect("a blended edge's segment")
    };
    for (c, &cf) in made.corners.iter().zip(&corner_faces) {
        for &(e, edge) in &c.sections {
            let mut parents = [faces[segment_of(edge)], cf];
            parents.sort();
            let n = body.derive_name_sorted("blend", key, role(BlendRole::Section), &parents, 0..2);
            body.rename(EntityId::Edge(e), n);
            created.insert(n);
        }
    }
    let blend_faces: BTreeSet<FaceId> = made
        .segments
        .iter()
        .map(|s| s.face)
        .chain(made.corners.iter().map(|c| c.face))
        .collect();
    // Rails, and the faces they roll on keep their names.
    for (k, s) in made.segments.iter().enumerate() {
        for side in 0..2 {
            let many = s.rails[side].len() > 1;
            for (i, &e) in s.rails[side].iter().enumerate() {
                let mut parents = vec![faces[k], s.faces[side]];
                if many {
                    parents.push(Name::from_u128(i as u128));
                }
                let n = body.derive_name("blend", key, role(BlendRole::Rail), &parents);
                body.rename(EntityId::Edge(e), n);
                created.insert(n);
                let fins: Vec<FinId> = body.edge_fins(e).collect();
                for f in fins {
                    let face = face_of(body, f);
                    if !blend_faces.contains(&face) {
                        if side == 0 && body.faces[face].name != s.faces[0] {
                            body.rename(EntityId::Face(face), s.faces[0]);
                        }
                        modified.insert(EntityId::Face(face));
                    }
                }
            }
        }
    }
    for &(e, k, end, vertex) in &made.ends {
        // A blend may end twice on one face: the vertex it took away tells
        // the ends apart. An open end has no end face.
        let n = match end {
            Some(end) => body.derive_name(
                "blend",
                key,
                role(BlendRole::End),
                &[faces[k], body.faces[end].name, vertex],
            ),
            None => body.derive_name("blend", key, role(BlendRole::Open), &[faces[k], vertex]),
        };
        body.rename(EntityId::Edge(e), n);
        created.insert(n);
    }
    // Trims: the edge where two blends meet is a section between them,
    // the wide one's end curve an end.
    for t in &made.trims {
        let mut parents = t.edges.map(|e| faces[segment_of(e)]);
        parents.sort();
        let n = body.derive_name_sorted("blend", key, role(BlendRole::Section), &parents, 0..2);
        body.rename(EntityId::Edge(t.edge), n);
        created.insert(n);
        if let Some((e, face)) = t.end {
            let n = body.derive_name(
                "blend",
                key,
                role(BlendRole::End),
                &[
                    faces[segment_of(t.edges[1])],
                    body.faces[face].name,
                    t.vertex,
                ],
            );
            body.rename(EntityId::Edge(e), n);
            created.insert(n);
        }
    }
    // Mitres are sections between the chamfers either side.
    for m in &made.mitres {
        for &(e, [a, b]) in &m.edges {
            let mut parents = [faces[segment_of(a)], faces[segment_of(b)]];
            parents.sort();
            let n = body.derive_name_sorted("blend", key, role(BlendRole::Section), &parents, 0..2);
            body.rename(EntityId::Edge(e), n);
            created.insert(n);
        }
    }
    // A closed chain of two blend faces meets itself twice, at two
    // smooth joins between the same faces (a hole's rim of two half
    // circles, #723): there the vertex the blend took away tells the
    // sections apart, as it tells ends apart.
    let pair = |a: usize, b: usize| {
        let mut p = [faces[a], faces[b]];
        p.sort();
        p
    };
    let mut pairs: BTreeMap<[Name; 2], usize> = BTreeMap::new();
    for &(_, [a, b], _) in &made.sections {
        *pairs.entry(pair(a, b)).or_default() += 1;
    }
    for &(e, [a, b], vertex) in &made.sections {
        let mut parents = pair(a, b).to_vec();
        if pairs[&pair(a, b)] > 1 {
            parents.push(vertex);
        }
        let n = body.derive_name_sorted("blend", key, role(BlendRole::Section), &parents, 0..2);
        body.rename(EntityId::Edge(e), n);
        created.insert(n);
    }
    // Every vertex on a blend face, from the edges meeting there.
    let mut vertices: BTreeSet<VertexId> = BTreeSet::new();
    for &f in &blend_faces {
        for l in body.face_loops(f) {
            if let Some(v) = body.loops[l].vertex {
                vertices.insert(v);
            }
            for fin in body.loop_fins(l) {
                vertices.insert(body.start_of(fin));
            }
        }
    }
    for v in vertices {
        let mut parents: Vec<Name> = body
            .vertex_edges(v)
            .iter()
            .map(|&e| body.edges[e].name)
            .collect();
        parents.sort();
        let n = body.derive_name_sorted(
            "blend",
            key,
            role(BlendRole::Vertex),
            &parents,
            0..parents.len(),
        );
        body.rename(EntityId::Vertex(v), n);
        created.insert(n);
    }
    // The journal.
    let mut journal = Journal::new();
    let mut replaced: BTreeMap<Name, Vec<Name>> = BTreeMap::new();
    for (k, s) in made.segments.iter().enumerate() {
        for &e in &s.edges {
            replaced.entry(e).or_default().push(faces[k]);
        }
    }
    for (old, segs) in &made.replaced {
        let entry = replaced.entry(*old).or_default();
        entry.extend(segs.iter().map(|&k| faces[k]));
    }
    for m in &made.mitres {
        let entry = replaced.entry(m.vertex).or_default();
        entry.extend(m.chamfers.iter().map(|&e| faces[segment_of(e)]));
    }
    for t in &made.trims {
        let entry = replaced.entry(t.vertex).or_default();
        entry.extend(t.edges.map(|e| faces[segment_of(e)]));
    }
    for (c, &cf) in made.corners.iter().zip(&corner_faces) {
        let entry = replaced.entry(c.vertex).or_default();
        entry.push(cf);
        entry.extend(c.sections.iter().map(|&(_, e)| faces[segment_of(e)]));
    }
    for (old, mut new) in replaced {
        new.sort();
        new.dedup();
        journal.push(Event::Replaced { old, new });
    }
    for n in created {
        journal.push(Event::Created(n));
    }
    let mut changed: BTreeSet<Name> = BTreeSet::new();
    for entity in modified {
        if let Some(n) = body.name_of(entity)
            && !journal
                .events()
                .iter()
                .any(|e| matches!(e, Event::Created(c) if *c == n))
        {
            changed.insert(n);
        }
    }
    for n in changed {
        journal.push(Event::Modified(n));
    }
    journal
}

/// `journal` in the order [`name`] makes it, by name within each kind:
/// a blend run under its neutral key (#1711) makes it in the neutral
/// names' order, which renaming back leaves as it was.
pub(crate) fn in_name_order(journal: &Journal) -> Journal {
    let rank = |e: &Event| match e {
        Event::Replaced { old, .. } => (0, *old),
        Event::Created(n) => (1, *n),
        Event::Modified(n) => (2, *n),
        _ => (3, Name::from_u128(0)),
    };
    let mut events = journal.events().to_vec();
    events.sort_by_key(rank);
    let mut out = Journal::new();
    for e in events {
        out.push(e);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name `name` derives from parents it sorted is noted as
    /// sorted (plan 25.C), so a blend run under its neutral key names its
    /// result as main does (ryukei 31.C).
    #[test]
    fn sorted_parents_are_noted() {
        use crate::blend::{BlendKind, EdgeBlend, blend};
        use crate::geom::Rigid;
        use crate::name::record::recording;
        let (b, _) = crate::primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let v = b.vertices().next().unwrap();
        let blends: Vec<EdgeBlend> = b
            .edges()
            .filter(|&e| b.edges[e].start == v || b.edges[e].end == v)
            .map(|e| EdgeBlend {
                edge: b.edges[e].name,
                kind: BlendKind::Fillet { radius: 0.1 },
            })
            .collect();
        let (r, seen) = recording(|| blend(OpKey(2), &b, &blends));
        r.unwrap();
        let unnoted: Vec<_> = seen
            .names
            .values()
            // Rails' and ends' parents are positional (the blend face,
            // then what it meets); these four roles' are sorted.
            .filter(|d| {
                matches!(
                    d.role,
                    Role::Blend(
                        BlendRole::Face
                            | BlendRole::Corner
                            | BlendRole::Section
                            | BlendRole::Vertex
                    )
                ) && d.parents.len() > 1
                    && d.sorted.is_none()
            })
            .map(|d| d.role)
            .collect();
        assert!(unnoted.is_empty(), "{unnoted:?}");
    }

    /// The journal comes in `name`'s order, by name within each kind of
    /// event, whatever order the run made it in (ryukei 31.C: a blend run
    /// under its neutral key makes it in neutral names' order).
    #[test]
    fn the_journal_is_in_name_order() {
        use crate::blend::{BlendKind, EdgeBlend, blend};
        use crate::geom::Rigid;
        let (b, _) = crate::primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let blends: Vec<EdgeBlend> = b
            .edges()
            .map(|e| EdgeBlend {
                edge: b.edges[e].name,
                kind: BlendKind::Fillet { radius: 0.1 },
            })
            .collect();
        let (_, j) = blend(OpKey(2), &b, &blends).unwrap();
        let rank = |e: &Event| match e {
            Event::Replaced { old, .. } => (0, *old),
            Event::Created(n) => (1, *n),
            Event::Modified(n) => (2, *n),
            other => panic!("{other:?}"),
        };
        let ranks: Vec<_> = j.events().iter().map(rank).collect();
        assert!(ranks.windows(2).all(|w| w[0] < w[1]), "{ranks:?}");
    }

    /// A blend under its neutral key writes its result's recipes as the
    /// caller's key would have (ryukei 31.C): on a block whose names are
    /// already in slot order, so every tie falls alike under either key,
    /// the wrapped blend's bytes are the direct run's, recipes included.
    #[test]
    fn a_wrapped_blend_writes_the_callers_recipes() {
        use crate::blend::{BlendKind, EdgeBlend, blend, blend_in};
        use crate::codec::{encode_body, encode_journal};
        use crate::geom::Rigid;
        let (b, _) = crate::primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY).unwrap();
        let to = crate::name::neutral::index_names(&b);
        let b = b.renamed(|n| to[&n]).unwrap();
        let blends: Vec<EdgeBlend> = b
            .edges()
            .map(|e| EdgeBlend {
                edge: b.edges[e].name,
                kind: BlendKind::Fillet { radius: 0.1 },
            })
            .collect();
        let (wb, wj) = blend(OpKey(2), &b, &blends).unwrap();
        let (db, dj) = crate::work::run(&crate::work::Work::unlimited(), |m| {
            blend_in(OpKey(2), &b, &blends, m)
        })
        .unwrap();
        let blended = wb
            .faces()
            .filter_map(|f| wb.recipe(wb.faces[f].name))
            .filter(|r| r.starts_with("blend#2("))
            .count();
        assert!(blended > 0);
        assert_eq!(encode_journal(&wj), encode_journal(&dj));
        assert_eq!(encode_body(&wb), encode_body(&db));
    }
}
