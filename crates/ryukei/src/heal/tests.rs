use super::*;
use crate::geom::{Curve, Rigid, Surface, Vector3};
use crate::name::Derive;
use crate::name::{Event, Role};
use crate::primitive;
use crate::topo::{FaceId, Sense, ShellId};
use crate::{HealError, check};
use std::collections::BTreeMap;

/// [`orient::loops`] with nothing to stop it.
fn loops(s: &mut Shape, names: &names::Names) -> Result<Vec<Name>, Error> {
    orient::loops(s, names, &Meter::new(&Work::unlimited()))
}

/// #2674: a cancel while loops are read waits for the sample in hand and
/// no more. On a part of large spline faces the step takes half a minute,
/// and nothing in it looked at the cancel. Counted, never timed: the flag
/// is set as the `at`th sample is projected, and that is the last one.
#[test]
fn reading_loops_stops_at_the_sample_in_hand() {
    let s = plain(&disc_with_hole(0.1, 5e-4, 1.2e-3, 0.0));
    let names = names::names(OpKey(7), &s);
    let free = Work::unlimited();
    let m = Meter::new(&free);
    assert_eq!(orient::loops(&mut s.clone(), &names, &m), Ok(vec![]));
    let all = free.projections();
    assert!(all > 100, "{all} samples");
    assert_eq!(m.spent(), 0, "counted, not charged");
    for at in 1..all {
        let flag = std::sync::atomic::AtomicBool::new(false);
        let w = Work::unlimited()
            .with_cancel(&flag)
            .cancelling_at_projection(at);
        let got = orient::loops(&mut s.clone(), &names, &Meter::new(&w));
        assert_eq!(got, Err(Error::Cancelled), "cancelled at {at} of {all}");
        assert_eq!(w.projections(), at, "samples read, cancelled at {at}");
    }
}

/// A body's faces, loops and edges as a shape, as a file without seams
/// would give them: no pcurves, every tolerance 0, the outer shell of
/// each solid the one with the largest box.
pub(crate) fn plain(b: &Body) -> Shape {
    shape_of(b, false)
}

/// [`plain`], with each fin's pcurve as the file's where its map is the
/// identity.
fn with_pcurves(b: &Body) -> Shape {
    shape_of(b, true)
}

fn shape_of(b: &Body, pcurves: bool) -> Shape {
    let mut s = Shape::default();
    let mut surfaces = BTreeMap::new();
    let mut curves = BTreeMap::new();
    let mut vertices = BTreeMap::new();
    let mut edges = BTreeMap::new();
    for v in b.vertices() {
        vertices.insert(v, s.vertices.len());
        s.vertices.push(Vertex {
            point: b.vertices[v].point,
            tolerance: 0.0,
            seam: false,
        });
    }
    for e in b.edges() {
        let edge = &b.edges[e];
        let c = *curves.entry(edge.curve).or_insert_with(|| {
            s.curves.push(b.curves[edge.curve].clone());
            s.curves.len() - 1
        });
        edges.insert(e, s.edges.len());
        s.edges.push(Edge {
            curve: c,
            interval: edge.interval,
            start: vertices[&edge.start],
            end: vertices[&edge.end],
            tolerance: 0.0,
        });
    }
    let mut faces: BTreeMap<FaceId, usize> = BTreeMap::new();
    for f in b.faces() {
        let face = &b.faces[f];
        let surface = *surfaces.entry(face.surface).or_insert_with(|| {
            s.surfaces.push(b.surfaces[face.surface].clone());
            s.surfaces.len() - 1
        });
        let loops = b
            .face_loops(f)
            .map(|l| match b.loops[l].vertex {
                Some(v) => Loop::Vertex(vertices[&v]),
                None => Loop::Edges(
                    b.loop_fins(l)
                        .map(|fin| Use {
                            edge: edges[&b.fins[fin].edge],
                            sense: b.fins[fin].sense,
                            pcurve: b.fins[fin]
                                .pcurve
                                .filter(|p| pcurves && p.map == [0.0, 1.0])
                                .map(|p| {
                                    s.curves2.push(b.curves2[p.curve].clone());
                                    s.curves2.len() - 1
                                }),
                        })
                        .collect(),
                ),
            })
            .collect();
        faces.insert(f, s.faces.len());
        s.faces.push(Face {
            surface,
            sense: face.sense,
            loops,
            tolerance: 0.0,
        });
    }
    for r in b.regions().skip(1) {
        let mut shells: Vec<(f64, usize)> = Vec::new();
        for sh in b.region_shells(r).collect::<Vec<ShellId>>() {
            let list: Vec<usize> = b.shell_faces(sh).map(|f| faces[&f]).collect();
            let size = b
                .shell_faces(sh)
                .map(|f| crate::intersect::face_box(b, f))
                .reduce(|x, y| x.union(&y))
                .map_or(0.0, |x| (x.max() - x.min()).length());
            shells.push((size, s.shells.len()));
            s.shells.push(Shell {
                faces: list,
                closed: true,
            });
        }
        let outer = shells
            .iter()
            .copied()
            .reduce(|a, b| if b.0 > a.0 { b } else { a })
            .expect("a shell")
            .1;
        s.solids.push(Solid {
            outer,
            voids: shells.iter().map(|x| x.1).filter(|&x| x != outer).collect(),
        });
    }
    s
}

fn tilted() -> Rigid {
    Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7)
}

fn heal_ok(s: &Shape) -> (Body, Journal, HealReport) {
    let out = heal(OpKey(7), s, &HealOptions::default()).unwrap();
    assert_eq!(check::check(&out.0), []);
    out
}

#[test]
fn a_block_heals_to_the_same_block() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let (h, journal, report) = heal_ok(&plain(&b));
    assert_eq!(h.counts(), b.counts());
    assert_eq!(report, HealReport::default());
    // Every face, edge and vertex is created, with its import name.
    let created: Vec<Name> = journal
        .events()
        .iter()
        .map(|e| match e {
            Event::Created(n) => *n,
            e => panic!("{e:?}"),
        })
        .collect();
    assert_eq!(created.len(), 6 + 12 + 8);
    let names = names::names(OpKey(7), &plain(&b));
    let mut all: Vec<Name> = names
        .faces
        .iter()
        .chain(&names.edges)
        .chain(&names.vertices)
        .copied()
        .collect();
    all.sort();
    let mut got = created.clone();
    got.sort();
    assert_eq!(got, all);
}

#[test]
fn names_follow_geometry_not_order() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let s = plain(&b);
    // The same faces listed the other way round, each loop starting
    // elsewhere.
    let mut t = s.clone();
    t.faces.reverse();
    for f in &mut t.faces {
        if let Loop::Edges(uses) = &mut f.loops[0] {
            uses.rotate_left(1);
        }
    }
    let n = t.faces.len();
    for sh in &mut t.shells {
        for f in &mut sh.faces {
            *f = n - 1 - *f;
        }
    }
    let (a, _, _) = heal_ok(&s);
    let (c, _, _) = heal_ok(&t);
    let names = |b: &Body| {
        let mut x: Vec<Name> = b.names.keys().copied().collect();
        x.sort();
        x
    };
    assert_eq!(names(&a), names(&c));
    // Another key, other names.
    let d = heal(OpKey(8), &s, &HealOptions::default()).unwrap().0;
    assert!(names(&a).iter().all(|n| d.by_name(*n).is_none()));
}

#[test]
fn equal_hashes_take_ordinals_by_their_neighbours() {
    let hashes = [5, 9, 5, 5];
    let near = [vec![3], vec![1], vec![2], vec![2]];
    let n = names::named(OpKey(1), ImportRole::Edge, &hashes, &near);
    let by = |h: u128, o: u128| {
        Name::derive(
            OpKey(1),
            Role::Import(ImportRole::Edge),
            &[Name::from_u128(h), Name::from_u128(o)],
        )
    };
    assert_eq!(n, [by(5, 2), by(9, 0), by(5, 0), by(5, 1)]);
}

#[test]
fn turned_and_closed_primitives_heal() {
    // Primitives without seam edges or poles bounded: a cylinder's side
    // is one face between two circles.
    for b in [
        primitive::cylinder(OpKey(1), 1.0, 2.0, &tilted())
            .unwrap()
            .0,
        primitive::cone(OpKey(1), 1.0, 2.0, &tilted()).unwrap().0,
        primitive::frustum(OpKey(1), 1.0, 0.4, 2.0, &tilted())
            .unwrap()
            .0,
        primitive::sphere(OpKey(1), 1.0, &tilted()).unwrap().0,
        primitive::torus(OpKey(1), 2.0, 0.5, &tilted()).unwrap().0,
    ] {
        let (h, _, _) = heal_ok(&plain(&b));
        assert_eq!(h.counts(), b.counts());
    }
}

#[test]
fn a_cavity_is_built_in_its_solid() {
    let hollow = hollow();
    assert_eq!(hollow.counts().shells, 2);
    let s = plain(&hollow);
    assert_eq!(s.solids.len(), 1);
    assert_eq!(s.solids[0].voids.len(), 1);
    let (h, _, _) = heal_ok(&s);
    assert_eq!(h.counts(), hollow.counts());
}

#[test]
fn an_open_shell_names_its_free_edges() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = plain(&b);
    let names = names::names(OpKey(7), &s);
    let gone = s.faces.len() - 1;
    let Loop::Edges(uses) = &s.faces[gone].loops[0] else {
        panic!()
    };
    let mut free: Vec<Name> = uses.iter().map(|u| names.edges[u.edge]).collect();
    free.sort();
    s.faces[gone].loops.clear();
    s.faces[gone].loops.push(Loop::Vertex(0));
    // The face's own edges are now used once.
    match heal(OpKey(7), &s, &HealOptions::default()) {
        Err(Error::InvalidHeal(HealError::OpenShell { free_edges })) => {
            assert_eq!(free_edges, free)
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_use_run_the_wrong_way_is_misoriented() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = plain(&b);
    let Loop::Edges(uses) = &mut s.faces[0].loops[0] else {
        panic!()
    };
    // One use of a loop against the rest: no face can be turned to agree.
    uses[0].sense = uses[0].sense.flipped();
    let names = names::names(OpKey(7), &s);
    match heal(OpKey(7), &s, &HealOptions::default()) {
        Err(Error::InvalidHeal(HealError::Misoriented { at })) => {
            assert!(names.edges.contains(&at))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn malformed_shapes_are_refused() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let s = plain(&b);
    let refused = |s: &Shape| {
        matches!(
            heal(OpKey(7), s, &HealOptions::default()),
            Err(Error::InvalidHeal(HealError::Malformed { .. }))
        )
    };
    let mut t = s.clone();
    t.edges[0].curve = 99;
    assert!(refused(&t));
    let mut t = s.clone();
    t.edges[0].interval = [1.0, 1.0];
    assert!(refused(&t));
    let mut t = s.clone();
    t.shells[0].faces.pop();
    assert!(refused(&t));
    let mut t = s.clone();
    t.solids.clear();
    assert!(refused(&t));
    let mut t = s.clone();
    t.vertices[0].tolerance = f64::NAN;
    assert!(refused(&t));
}

#[test]
fn approximated_faces_are_reported_and_capped() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = plain(&b);
    s.faces[2].tolerance = 3e-7;
    let names = names::names(OpKey(7), &s);
    let (h, _, report) = heal_ok(&s);
    assert_eq!(report.approximated, [(names.faces[2], 3e-7)]);
    // The face's edges and vertices take its bound.
    let Loop::Edges(uses) = &s.faces[2].loops[0] else {
        panic!()
    };
    for u in uses {
        let e = h.by_name(names.edges[u.edge]).unwrap();
        let crate::topo::EntityId::Edge(e) = e else {
            panic!()
        };
        assert_eq!(h.edges[e].tolerance.get(), 3e-7);
    }
    assert_eq!(report.tolerances.len(), 4 + 4);
    s.faces[2].tolerance = 2e-4;
    assert_eq!(
        heal(OpKey(7), &s, &HealOptions::default()).unwrap_err(),
        HealError::GapTooLarge {
            entity: names.faces[2],
            gap: 2e-4
        }
        .into()
    );
}

#[test]
fn a_vertex_off_its_curve_is_a_gap() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = plain(&b);
    let p = s.vertices[0].point;
    s.vertices[0].point = crate::geom::Point3::new(p.x + 1e-3, p.y, p.z);
    let names = names::names(OpKey(7), &s);
    match heal(OpKey(7), &s, &HealOptions::default()) {
        Err(Error::InvalidHeal(HealError::GapTooLarge { entity, .. })) => {
            assert!(names.vertices.contains(&entity) || names.edges.contains(&entity))
        }
        other => panic!("{other:?}"),
    }
}

/// Two cylinders crossed at right angles, united: their intersection
/// edges are splines, with fitted pcurves on both.
fn crossed() -> Body {
    use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let a = primitive::cylinder(
        OpKey(1),
        1.0,
        4.0,
        &Rigid::translation(Vector3::new(0.0, 0.0, -2.0)),
    )
    .unwrap()
    .0;
    let turn = Rigid::rotation(crate::geom::UnitVector3::X, core::f64::consts::FRAC_PI_2);
    let b = primitive::cylinder(
        OpKey(2),
        0.6,
        4.0,
        &Rigid::translation(Vector3::new(0.0, 2.0, 0.0)),
    )
    .unwrap()
    .0;
    boolean(
        OpKey(3),
        BooleanOp::Unite,
        &a,
        &[Tool {
            key: ToolKey(1),
            body: &b,
            place: turn,
        }],
    )
    .unwrap()
    .0
}

#[test]
fn pcurves_no_formula_gives_are_fitted() {
    let b = crossed();
    let nurbs = b
        .edges()
        .filter(|&e| matches!(b.curves[b.edges[e].curve], crate::geom::Curve::Nurbs(_)))
        .count();
    assert!(nurbs > 0);
    let (h, _, report) = heal_ok(&plain(&b));
    assert_eq!(h.counts(), b.counts());
    // Fitted pcurves within resolution need no larger tolerance.
    assert!(report.tolerances.iter().all(|t| t.1 <= 1e-7), "{report:?}");
}

#[test]
fn a_files_pcurves_are_used_where_they_fit() {
    let b = crossed();
    let s = with_pcurves(&b);
    assert!(!s.curves2.is_empty());
    let (h, _, _) = heal_ok(&s);
    // The intersection edges' pcurves are the file's, bit for bit.
    let theirs: Vec<String> = s.curves2.iter().map(crate::topo::dump::curve2).collect();
    let used = h
        .fins()
        .filter_map(|f| h.fins[f].pcurve)
        .filter(|p| theirs.contains(&crate::topo::dump::curve2(&h.curves2[p.curve])))
        .count();
    assert!(used > 0);
    // A pcurve off its edge is not used: the edge's is fitted instead.
    let mut t = s.clone();
    for c in &mut t.curves2 {
        if let crate::geom::Curve2::Nurbs2(n) = c {
            let pts: Vec<crate::geom::Point2> = n
                .control_points()
                .map(|p| crate::geom::Point2::new(p.x + 0.1, p.y))
                .collect();
            *c = crate::geom::Curve2::Nurbs2(std::sync::Arc::new(
                crate::geom::NurbsCurve2::new(n.knots().clone(), pts, Some(n.weights().to_vec()))
                    .unwrap(),
            ));
        }
    }
    heal_ok(&t);
}

/// Each entity's geometry as text, sorted: what a round trip must keep.
fn geometry(b: &Body) -> (Vec<String>, Vec<String>, Vec<String>) {
    use crate::topo::dump;
    let mut s: Vec<String> = b
        .faces()
        .map(|f| {
            format!(
                "{} {:?}",
                dump::surface(&b.surfaces[b.faces[f].surface]),
                b.faces[f].sense
            )
        })
        .collect();
    let mut c: Vec<String> = b
        .edges()
        .map(|e| dump::curve(&b.curves[b.edges[e].curve]))
        .collect();
    let mut p: Vec<String> = b
        .vertices()
        .map(|v| dump::point(b.vertices[v].point))
        .collect();
    s.sort();
    c.sort();
    p.sort();
    (s, c, p)
}

/// `b` written with seams and healed again: the same faces on the same
/// surfaces, edges on the same curves and vertices at the same points;
/// and healing what it gives written again is the same body.
pub(crate) fn round_trip(b: &Body) -> Body {
    let s = seamed(b, 1e-7).unwrap();
    // Every face of the shape is cut open: no periodic face wraps.
    for (k, f) in s.faces.iter().enumerate() {
        for l in &f.loops {
            if let Loop::Edges(uses) = l {
                for u in uses {
                    if let Some(p) = u.pcurve {
                        let e = &s.edges[u.edge];
                        assert!(
                            crate::pcurve::fits(
                                &s.surfaces[f.surface],
                                &s.curves[e.curve],
                                e.interval,
                                1e-7,
                                &(s.curves2[p].clone(), [0.0, 1.0])
                            ),
                            "face {k}: a pcurve off its edge"
                        );
                    }
                }
            }
        }
    }
    let (h, _, _) = heal(OpKey(9), &s, &HealOptions::default()).unwrap();
    assert_eq!(check::check(&h), [], "{}", h.dump());
    assert_eq!(h.counts(), b.counts());
    assert_eq!(geometry(&h), geometry(b));
    let again = heal(
        OpKey(9),
        &seamed(&h, 1e-7).unwrap(),
        &HealOptions::default(),
    )
    .unwrap()
    .0;
    assert_eq!(again.dump(), h.dump());
    h
}

#[test]
fn primitives_round_trip_through_seams() {
    let t = tilted();
    let k = OpKey(1);
    for b in [
        primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap().0,
        primitive::cylinder(k, 1.0, 2.0, &t).unwrap().0,
        primitive::cone(k, 1.0, 2.0, &t).unwrap().0,
        primitive::frustum(k, 1.0, 0.4, 2.0, &t).unwrap().0,
        primitive::sphere(k, 1.0, &t).unwrap().0,
        primitive::torus(k, 2.0, 0.5, &t).unwrap().0,
    ] {
        round_trip(&b);
    }
}

#[test]
fn seamed_shapes_say_where_their_entities_come_from() {
    let k = OpKey(1);
    for b in [
        primitive::block(k, 1.0, 2.0, 3.0, &tilted()).unwrap().0,
        primitive::cylinder(k, 1.0, 2.0, &tilted()).unwrap().0,
        primitive::sphere(k, 1.0, &tilted()).unwrap().0,
        primitive::torus(k, 2.0, 0.5, &tilted()).unwrap().0,
    ] {
        let (s, o) = seamed_with_origins(&b, 1e-7).unwrap();
        assert_eq!(s, seamed(&b, 1e-7).unwrap());
        assert_eq!(o.faces.len(), s.faces.len());
        assert_eq!(o.edges.len(), s.edges.len());
        assert_eq!(o.vertices.len(), s.vertices.len());
        // Every body face once; every body edge and vertex at least once.
        let mut faces = o.faces.clone();
        faces.sort();
        assert_eq!(faces, b.faces().collect::<Vec<_>>());
        for e in b.edges() {
            assert!(o.edges.contains(&Some(e)));
        }
        for v in b.vertices() {
            assert!(o.vertices.contains(&Some(v)));
        }
        for (i, edge) in s.edges.iter().enumerate() {
            match o.edges[i] {
                // A body edge or a piece of one: on its curve, between
                // points of it.
                Some(e) => {
                    let curve = &b.curves[b.edges[e].curve];
                    for t in edge.interval {
                        let p = s.curves[edge.curve].point(t);
                        assert!(curve.project(p).point.distance(p) < 1e-9);
                    }
                }
                // A seam: one face uses it twice.
                None => {
                    let uses = s
                        .faces
                        .iter()
                        .flat_map(|f| &f.loops)
                        .filter_map(|l| match l {
                            Loop::Edges(u) => Some(u),
                            Loop::Vertex(_) => None,
                        })
                        .flatten()
                        .filter(|u| u.edge == i)
                        .count();
                    assert_eq!(uses, 2);
                }
            }
        }
        for (i, v) in s.vertices.iter().enumerate() {
            match o.vertices[i] {
                Some(x) => assert_eq!(v.point, b.vertices[x].point),
                None => assert!(v.seam),
            }
        }
    }
}

#[test]
fn seams_and_poles_are_reported() {
    let b = primitive::sphere(OpKey(1), 1.0, &tilted()).unwrap().0;
    let s = seamed(&b, 1e-7).unwrap();
    // One face, one loop: the seam there and back between the poles.
    assert_eq!(s.faces.len(), 1);
    let Loop::Edges(uses) = &s.faces[0].loops[0] else {
        panic!()
    };
    assert_eq!(uses.len(), 2);
    assert_eq!(uses[0].edge, uses[1].edge);
    let (_, journal, report) = heal_ok(&s);
    assert_eq!(report.seams.len(), 1);
    assert_eq!(report.poles.len(), 2);
    assert!(
        journal
            .events()
            .iter()
            .any(|e| *e == Event::Deleted(report.seams[0]))
    );
}

/// Edge `e` of a shape moved by `by`, onto a curve of its own.
fn move_edge(s: &mut Shape, e: usize, by: Vector3) {
    let c = s.curves[s.edges[e].curve].transformed(&Rigid::translation(by));
    s.curves.push(c);
    s.edges[e].curve = s.curves.len() - 1;
}

/// The middle of edge `e`.
fn middle(s: &Shape, e: usize) -> crate::geom::Point3 {
    let x = &s.edges[e];
    s.curves[x.curve].point((x.interval[0] + x.interval[1]) / 2.0)
}

/// The built entity a name names.
fn built(b: &Body, n: Name) -> crate::topo::EntityId {
    b.by_name(n)
        .unwrap_or_else(|| panic!("{n} is not in the body"))
}

#[test]
fn gaps_under_the_cap_are_covered_by_tolerances() {
    use crate::topo::EntityId;
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = plain(&b);
    // Off its faces, away from the block's middle (at right angles to the
    // edge), by 3 µm, its vertices with it: tightening puts the edge back
    // on its faces, but its vertices stay where the file put them.
    let away = (middle(&s, 0) - crate::geom::Point3::new(0.5, 1.0, 1.5))
        .normalize()
        .unwrap();
    move_edge(&mut s, 0, away.get() * 3e-6);
    for v in [s.edges[0].start, s.edges[0].end] {
        s.vertices[v].point += away.get() * 3e-6;
    }
    let names = names::names(OpKey(7), &s);
    let (h, _, report) = heal_ok(&s);
    assert_eq!(report.tightened, [names.edges[0]]);
    let EntityId::Edge(e) = built(&h, names.edges[0]) else {
        panic!()
    };
    // The edge's tolerance covers its vertices, 3 µm from its ends, on
    // top of its own (its pcurves' images end that far from them too),
    // and theirs covers them; so the body meshes.
    let t = h.edges[e].tolerance.get();
    assert!((3e-6..=3e-6 * 1.001 + 2e-8).contains(&t), "{t}");
    let m = crate::mesh::tessellate(&h, &crate::mesh::MeshParams::new(1e-2, 0.5)).unwrap();
    assert_eq!(m.faults, []);
    let ends = [h.edges[e].start, h.edges[e].end];
    for v in ends {
        let tv = h.vertices[v].tolerance.get();
        assert!((3e-6..=3e-6 * 1.001).contains(&tv), "{tv}");
    }
    for n in [names.edges[0]]
        .into_iter()
        .chain(ends.map(|v| h.vertices[v].name))
    {
        assert!(report.tolerances.iter().any(|x| x.0 == n));
    }
}

#[test]
fn gaps_on_analytic_surfaces_are_certified_tightly() {
    use crate::geom::{Circle, Curve};
    use crate::topo::EntityId;
    let b = primitive::cylinder(OpKey(1), 1.0, 2.0, &tilted())
        .unwrap()
        .0;
    let mut s = plain(&b);
    // One rim 2 µm wider than the cylinder.
    let rim = (0..s.edges.len())
        .find(|&e| matches!(s.curves[s.edges[e].curve], Curve::Circle(_)))
        .unwrap();
    let Curve::Circle(c) = &s.curves[s.edges[rim].curve] else {
        panic!()
    };
    let wider = Circle::new(*c.frame(), c.radius() + 2e-6).unwrap();
    s.curves.push(Curve::Circle(wider));
    s.edges[rim].curve = s.curves.len() - 1;
    // The gap from the cylinder, certified, is the 2 µm.
    let x = &s.edges[rim];
    let side = s
        .surfaces
        .iter()
        .find(|f| matches!(f, crate::geom::Surface::Cylinder(_)))
        .unwrap();
    let gap = gaps::edge_gap(&s.curves[x.curve], x.interval, side);
    assert!((2e-6..=2e-6 * 1.01 + 2e-10).contains(&gap), "{gap}");
    // Healing then puts it back on the cylinder.
    let names = names::names(OpKey(7), &s);
    let (h, _, report) = heal_ok(&s);
    assert_eq!(report.tightened, [names.edges[rim]]);
    let EntityId::Edge(e) = built(&h, names.edges[rim]) else {
        panic!()
    };
    assert!(h.edges[e].tolerance.get() <= 1e-7);
}

#[test]
fn a_gap_past_the_cap_is_refused_with_its_size() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = plain(&b);
    let away = (middle(&s, 0) - crate::geom::Point3::new(0.5, 1.0, 1.5))
        .normalize()
        .unwrap();
    move_edge(&mut s, 0, away.get() * 2e-4);
    let names = names::names(OpKey(7), &s);
    let e = &s.edges[0];
    let ours = [
        names.edges[0],
        names.vertices[e.start],
        names.vertices[e.end],
    ];
    match heal(OpKey(7), &s, &HealOptions::default()) {
        Err(Error::InvalidHeal(HealError::GapTooLarge { entity, gap })) => {
            assert!(ours.contains(&entity));
            assert!((1e-4..=2e-4 * (1.0 + 1e-9)).contains(&gap), "{gap}");
        }
        other => panic!("{other:?}"),
    }
    // A larger cap takes it.
    let wide = HealOptions {
        tolerance_cap: 1e-3,
        ..HealOptions::default()
    };
    let (h, _, _) = heal(OpKey(7), &s, &wide).unwrap();
    assert_eq!(check::check(&h), []);
}

/// A shape whose faces each have their own edges and vertices, as a
/// surface model writes them: face `k`'s copies moved by `nudge` along a
/// direction of its own.
fn unshared(s: &Shape, nudge: f64) -> Shape {
    let mut t = s.clone();
    t.edges.clear();
    t.vertices.clear();
    for k in 0..s.faces.len() {
        let dir = Vector3::new((k * 7 % 5) as f64 - 2.0, (k * 3 % 5) as f64 - 2.0, 1.0)
            .normalize()
            .unwrap();
        let by = Rigid::translation(dir.get() * nudge);
        let mut vertices: BTreeMap<usize, usize> = BTreeMap::new();
        let mut copy = |t: &mut Shape, v: usize| {
            *vertices.entry(v).or_insert_with(|| {
                t.vertices.push(Vertex {
                    point: by.apply_point(s.vertices[v].point),
                    ..s.vertices[v]
                });
                t.vertices.len() - 1
            })
        };
        let mut loops = s.faces[k].loops.clone();
        for l in &mut loops {
            match l {
                Loop::Vertex(v) => *v = copy(&mut t, *v),
                Loop::Edges(uses) => {
                    for u in uses {
                        let e = s.edges[u.edge];
                        t.curves.push(s.curves[e.curve].transformed(&by));
                        let (start, end) = (copy(&mut t, e.start), copy(&mut t, e.end));
                        t.edges.push(Edge {
                            curve: t.curves.len() - 1,
                            start,
                            end,
                            ..e
                        });
                        u.edge = t.edges.len() - 1;
                        u.pcurve = None;
                    }
                }
            }
        }
        t.faces[k].loops = loops;
    }
    t
}

#[test]
fn faces_with_their_own_edges_are_sewn() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let s = unshared(&plain(&b), 2e-7);
    assert_eq!(s.edges.len(), 24);
    let (h, journal, report) = heal_ok(&s);
    assert_eq!(h.counts(), b.counts());
    assert_eq!((report.sewn.len(), report.merged.len()), (12, 8));
    // Each sewn edge merges two of the file's, each vertex three.
    let mut merges: Vec<usize> = journal
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::Merged { parents, child } => {
                assert!(h.by_name(*child).is_some());
                Some(parents.len())
            }
            _ => None,
        })
        .collect();
    merges.sort();
    assert_eq!(merges, [vec![2; 12], vec![3; 8]].concat());
    // The tolerances cover where the copies were.
    assert!(report.tolerances.iter().all(|t| t.1 <= 1e-6));
    // A cylinder's rims are closed edges.
    let c = primitive::cylinder(OpKey(1), 1.0, 2.0, &tilted())
        .unwrap()
        .0;
    let (h, _, report) = heal_ok(&unshared(&plain(&c), 2e-7));
    assert_eq!(h.counts(), c.counts());
    assert_eq!(report.sewn.len(), 2);
}

#[test]
fn open_shells_sewn_together_are_one_solid() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = unshared(&plain(&b), 1e-7);
    // Two open shells of three faces each, as a surface model gives them.
    s.shells = vec![
        Shell {
            faces: vec![0, 1, 2],
            closed: false,
        },
        Shell {
            faces: vec![3, 4, 5],
            closed: false,
        },
    ];
    s.solids = vec![
        Solid {
            outer: 0,
            voids: vec![],
        },
        Solid {
            outer: 1,
            voids: vec![],
        },
    ];
    let (h, _, _) = heal_ok(&s);
    assert_eq!(h.counts(), b.counts());
}

#[test]
fn sewing_refuses_three_faces_at_an_edge_and_leaves_open_shells_open() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = unshared(&plain(&b), 0.0);
    // Face 0 twice: its edges have two candidates each that coincide.
    let mut twin = s.faces[0].clone();
    for l in &mut twin.loops {
        if let Loop::Edges(uses) = l {
            for u in uses {
                s.edges.push(s.edges[u.edge]);
                u.edge = s.edges.len() - 1;
            }
        }
    }
    s.faces.push(twin);
    s.shells[0].faces.push(s.faces.len() - 1);
    assert!(matches!(
        heal(OpKey(7), &s, &HealOptions::default()),
        Err(Error::InvalidHeal(HealError::NonManifold { .. }))
    ));
    // Without a face, its neighbours' copies of its edges stay free.
    let mut s = unshared(&plain(&b), 1e-7);
    s.faces.pop();
    s.shells[0].faces.retain(|&f| f < s.faces.len());
    match heal(OpKey(7), &s, &HealOptions::default()) {
        Err(Error::InvalidHeal(HealError::OpenShell { free_edges })) => {
            assert_eq!(free_edges.len(), 4)
        }
        other => panic!("{other:?}"),
    }
}

/// Splits the use of edge `e` in face `k` of `s` at parameter `t` with a
/// new vertex there: the face's loop runs the two pieces instead, and the
/// other face keeps `e` whole. Returns the new vertex and the pieces.
fn split_use(s: &mut Shape, k: usize, e: usize, t: f64) -> (usize, [usize; 2]) {
    let x = s.edges[e];
    let v = s.vertices.len();
    s.vertices.push(Vertex {
        point: s.curves[x.curve].point(t),
        tolerance: 0.0,
        seam: false,
    });
    let a = s.edges.len();
    s.edges.push(Edge {
        interval: [x.interval[0], t],
        end: v,
        ..x
    });
    s.edges.push(Edge {
        interval: [t, x.interval[1]],
        start: v,
        ..x
    });
    for l in &mut s.faces[k].loops {
        let Loop::Edges(list) = l else { continue };
        let Some(i) = list.iter().position(|u| u.edge == e) else {
            continue;
        };
        let u = list[i];
        let mut run = vec![Use { edge: a, ..u }, Use { edge: a + 1, ..u }];
        if u.sense == Sense::Reversed {
            run.reverse();
        }
        list.splice(i..=i, run);
    }
    (v, [a, a + 1])
}

#[test]
fn a_t_junction_is_split_and_sewn() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let mut s = unshared(&plain(&b), 1e-7);
    // Face 0's copy of its first edge split at a third of the way along:
    // its neighbour's copy stays whole.
    let Loop::Edges(list) = &s.faces[0].loops[0] else {
        panic!("a loop of edges")
    };
    let e = list[0].edge;
    let [t0, t1] = s.edges[e].interval;
    split_use(&mut s, 0, e, t0 + (t1 - t0) / 3.0);
    let names = names::names(OpKey(7), &s);
    let (h, journal, report) = heal_ok(&s);
    // The neighbour's edge is split there too: one vertex and one edge
    // more than the block.
    let (c, d) = (h.counts(), b.counts());
    assert_eq!(
        (c.faces, c.edges, c.vertices),
        (d.faces, d.edges + 1, d.vertices + 1)
    );
    assert_eq!(report.split.len(), 1);
    assert_ne!(report.split[0], names.edges[e]);
    assert!(journal.events().iter().any(|x| matches!(
        x,
        Event::Split { parent, children } if *parent == report.split[0] && children.len() == 2
    )));
    assert_eq!(report.sewn.len(), 13);
}

#[test]
fn two_t_junctions_in_one_loop_are_split_and_sewn() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let p = plain(&b);
    let mut s = unshared(&p, 1e-7);
    // The neighbours' copies of face 0's first two edges each split a
    // third of the way along: face 0 keeps both whole, so its one loop
    // is split twice.
    let Loop::Edges(list) = &p.faces[0].loops[0] else {
        panic!("a loop of edges")
    };
    let copies: Vec<(usize, usize)> = list[..2]
        .iter()
        .map(|u| {
            (1..p.faces.len())
                .find_map(|k| {
                    let Loop::Edges(other) = &p.faces[k].loops[0] else {
                        return None;
                    };
                    let i = other.iter().position(|w| w.edge == u.edge)?;
                    let Loop::Edges(copy) = &s.faces[k].loops[0] else {
                        return None;
                    };
                    Some((k, copy[i].edge))
                })
                .unwrap()
        })
        .collect();
    for (k, e) in copies {
        let [t0, t1] = s.edges[e].interval;
        split_use(&mut s, k, e, t0 + (t1 - t0) / 3.0);
    }
    let (h, _, report) = heal_ok(&s);
    let (c, d) = (h.counts(), b.counts());
    assert_eq!(
        (c.faces, c.edges, c.vertices),
        (d.faces, d.edges + 2, d.vertices + 2)
    );
    assert_eq!(report.split.len(), 2);
}

#[test]
fn a_t_junction_near_an_end_leaves_its_short_piece_out() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let mut s = unshared(&plain(&b), 1e-7);
    // Face 0's copy of its first edge split 50 nm before its end, the
    // short piece with no tolerance of its own.
    let Loop::Edges(list) = &s.faces[0].loops[0] else {
        panic!("a loop of edges")
    };
    let e = list[0].edge;
    let t1 = s.edges[e].interval[1];
    let (_, [_, short]) = split_use(&mut s, 0, e, t1 - 5e-8);
    let names = names::names(OpKey(7), &s);
    let (h, journal, report) = heal_ok(&s);
    assert_eq!(h.counts(), b.counts());
    assert!(report.split.is_empty());
    assert_eq!(report.collapsed, [names.edges[short]]);
    assert!(
        journal
            .events()
            .contains(&Event::Deleted(names.edges[short]))
    );
}

#[test]
fn an_edge_through_a_pole_is_split_there() {
    use crate::geom::{Circle, Frame, Plane, Point3, Sphere};
    // A hemisphere bounded by a meridian: one closed edge from the north
    // pole round through the south pole, as some writers frame a sphere.
    let o = Point3::new(0.0, 0.0, 0.0);
    let (x, y, z) = (
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    let sphere = Sphere::new(Frame::new(o, z, x).unwrap(), 1.0).unwrap();
    let plane = Plane::new(Frame::new(o, y * -1.0, x).unwrap());
    // From (0, 0, 1) at t = 0 through (1, 0, 0) and (0, 0, -1).
    let circle = Circle::new(Frame::new(o, y, z).unwrap(), 1.0).unwrap();
    let use_ = |sense| Use {
        edge: 0,
        sense,
        pcurve: None,
    };
    let s = Shape {
        surfaces: vec![Surface::Sphere(sphere), Surface::Plane(plane)],
        curves: vec![Curve::Circle(circle)],
        curves2: vec![],
        vertices: vec![Vertex {
            point: Point3::new(0.0, 0.0, 1.0),
            tolerance: 0.0,
            seam: false,
        }],
        edges: vec![Edge {
            curve: 0,
            interval: [0.0, core::f64::consts::TAU],
            start: 0,
            end: 0,
            tolerance: 0.0,
        }],
        faces: vec![
            Face {
                surface: 0,
                sense: Sense::Forward,
                loops: vec![Loop::Edges(vec![use_(Sense::Forward)])],
                tolerance: 0.0,
            },
            Face {
                surface: 1,
                sense: Sense::Forward,
                loops: vec![Loop::Edges(vec![use_(Sense::Reversed)])],
                tolerance: 0.0,
            },
        ],
        shells: vec![Shell {
            faces: vec![0, 1],
            closed: true,
        }],
        solids: vec![Solid {
            outer: 0,
            voids: vec![],
        }],
        sheets: vec![],
    };
    let names = names::names(OpKey(7), &s);
    let (h, journal, report) = heal_ok(&s);
    let c = h.counts();
    assert_eq!((c.faces, c.edges, c.vertices), (2, 2, 2));
    assert_eq!(report.split, [names.edges[0]]);
    assert!(journal.events().iter().any(|e| matches!(
        e,
        Event::Split { parent, children } if *parent == names.edges[0] && children.len() == 2
    )));
    // The new vertex is the south pole.
    assert!(
        h.vertices()
            .any(|v| h.vertices[v].point.distance(Point3::new(0.0, 0.0, -1.0)) < 1e-15)
    );
}

/// A plate with a round hole through it.
pub(crate) fn plate() -> Body {
    use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let block = primitive::block(OpKey(1), 4.0, 3.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(
        OpKey(2),
        0.5,
        3.0,
        &Rigid::translation(Vector3::new(1.5, 1.2, -1.0)),
    )
    .unwrap()
    .0;
    boolean(
        OpKey(3),
        BooleanOp::Subtract,
        &block,
        &[Tool {
            key: ToolKey(1),
            body: &rod,
            place: Rigid::IDENTITY,
        }],
    )
    .unwrap()
    .0
}

/// A face of the shape with two loops, the hole's loop's index, and the
/// face's index.
pub(crate) fn holed_face(s: &Shape) -> (usize, usize) {
    let k = s
        .faces
        .iter()
        .position(|f| f.loops.len() == 2 && matches!(s.surfaces[f.surface], Surface::Plane(_)))
        .unwrap();
    // The hole's loop is the one on the circle.
    let hole = s.faces[k]
        .loops
        .iter()
        .position(|l| match l {
            Loop::Edges(u) => matches!(s.curves[s.edges[u[0].edge].curve], Curve::Circle(_)),
            Loop::Vertex(_) => false,
        })
        .unwrap();
    (k, hole)
}

pub(crate) fn reverse_loop(s: &mut Shape, k: usize, l: usize) {
    let Loop::Edges(uses) = &mut s.faces[k].loops[l] else {
        panic!()
    };
    uses.reverse();
    for u in uses {
        u.sense = u.sense.flipped();
    }
}

#[test]
fn a_loop_run_against_its_face_is_reversed() {
    let b = plate();
    let s = plain(&b);
    let (k, hole) = holed_face(&s);
    let names = names::names(OpKey(7), &s);
    for l in [hole, 1 - hole] {
        let mut t = s.clone();
        reverse_loop(&mut t, k, l);
        let (h, journal, report) = heal_ok(&t);
        assert_eq!(h.counts(), b.counts());
        assert_eq!(report.reversed, [names.faces[k]]);
        assert!(journal.events().contains(&Event::Modified(names.faces[k])));
    }
    // Loops the file runs the right way are left alone.
    assert_eq!(heal_ok(&s).2.reversed, []);
}

#[test]
fn loops_that_cross_have_no_direction() {
    use crate::geom::Circle;
    let b = plate();
    let mut s = plain(&b);
    let (k, hole) = holed_face(&s);
    // The hole's circle moved over the plate's edge: it reads as an outer
    // loop running clockwise.
    let Loop::Edges(uses) = &s.faces[k].loops[hole] else {
        panic!()
    };
    let e = uses[0].edge;
    let Curve::Circle(c) = s.curves[s.edges[e].curve].clone() else {
        panic!()
    };
    let moved = crate::geom::Frame::new(
        c.frame().origin() + Vector3::new(-1.3, 0.0, 0.0),
        c.frame().z().get(),
        c.frame().x().get(),
    )
    .unwrap();
    s.curves
        .push(Curve::Circle(Circle::new(moved, c.radius()).unwrap()));
    s.edges[e].curve = s.curves.len() - 1;
    let names = names::names(OpKey(7), &s);
    assert_eq!(
        heal(OpKey(7), &s, &HealOptions::default()).unwrap_err(),
        HealError::SelfCrossingLoop {
            face: names.faces[k]
        }
        .into()
    );
}

#[test]
fn a_ring_narrower_than_its_samples_sagitta_keeps_its_loops() {
    // A tube whose wall is 39 µm round circles of 2.8 mm (a Voron 2.4's
    // NEMA17 stepper, #240), its bore's vertex a third of a sample step
    // round from its outside's: at 16 samples a circle the bore's middle
    // lies outside the outside's polygon, so the loops seemed to cross and
    // healing refused them. They are judged again on denser samples.
    use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let (outer, inner, h) = (2.8448e-3, 2.80543e-3, 1e-3);
    let rod = primitive::cylinder(OpKey(1), outer, h, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let bore = primitive::cylinder(OpKey(2), inner, 3.0 * h, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let turn = Rigid::rotation(
        crate::geom::UnitVector3::Z,
        0.555, // about 31.8 degrees
    )
    .then_after(&Rigid::translation(Vector3::new(0.0, 0.0, -h)));
    let tube = boolean(
        OpKey(3),
        BooleanOp::Subtract,
        &rod,
        &[Tool {
            key: ToolKey(1),
            body: &bore,
            place: turn,
        }],
    )
    .unwrap()
    .0;
    let s = plain(&tube);
    let (h, _, report) = heal_ok(&s);
    assert_eq!(h.counts(), tube.counts());
    assert_eq!(report.reversed, []);
}

/// A plate `radius` in radius and as thick, with a hole `hole` in radius
/// whose middle is `inset` in from the rim at `angle` round it.
fn disc_with_hole(radius: f64, hole: f64, inset: f64, angle: f64) -> Body {
    use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let disc = primitive::cylinder(OpKey(1), radius, radius, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(OpKey(2), hole, 3.0 * radius, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let d = radius - inset;
    let place = Rigid::translation(Vector3::new(
        d * crate::math::cos(angle),
        d * crate::math::sin(angle),
        -radius,
    ));
    let body = &rod;
    let key = ToolKey(1);
    boolean(
        OpKey(3),
        BooleanOp::Subtract,
        &disc,
        &[Tool { key, body, place }],
    )
    .unwrap()
    .0
}

/// [`disc_with_hole`] as a shape, its hole's wall and circles moved there
/// after the fact, so that the hole may be smaller and nearer the rim than a boolean
/// takes.
fn near_rim(radius: f64, hole: f64, inset: f64, angle: f64) -> Shape {
    use crate::geom::{Circle, Cylinder, Frame, Point3};
    let mut s = plain(&disc_with_hole(radius, 0.01 * radius, 0.05 * radius, 0.0));
    let d = radius - inset;
    let (x, y) = (d * crate::math::cos(angle), d * crate::math::sin(angle));
    for w in &mut s.surfaces {
        let Surface::Cylinder(old) = w else { continue };
        if old.radius() > 0.5 * radius {
            continue;
        }
        let (z, x0) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
        let frame = Frame::new(Point3::new(x, y, 0.0), z, x0).unwrap();
        *w = Surface::Cylinder(Cylinder::new(frame, hole).unwrap());
    }
    for c in &mut s.curves {
        let Curve::Circle(old) = c else { continue };
        if old.radius() > 0.5 * radius {
            continue;
        }
        let f = old.frame();
        let middle = Point3::new(x, y, f.origin().z);
        let frame = Frame::new(middle, f.z().get(), f.x().get()).unwrap();
        *c = Curve::Circle(Circle::new(frame, hole).unwrap());
    }
    s
}

/// A hole between a round rim and the 16-sided polygon the rim is first
/// read as lies in the face, though outside that polygon (issue #2829):
/// its loop stays as the file has it, or is turned back where the file
/// ran it the wrong way. It was reversed, the hole's wall turned over to
/// match, and the read called a success.
#[test]
fn a_hole_near_a_round_rim_keeps_its_loop() {
    let step = core::f64::consts::TAU / 16.0;
    let insets = [1e-2, 2.1e-3, 1.5e-3, 1e-3, 3e-4, 5e-5, 1e-5, 3e-7, 3e-8];
    let small = insets.map(|inset| (0.1, inset * 0.4, inset));
    // The last a micrometre of wall left by a 3 mm hole, where the loops
    // seem to cross long after the hole's place is told.
    let close = (1.1, 1.5e-3, 1.501e-3);
    for (radius, hole, inset) in small.into_iter().chain([close]) {
        for turn in [0.0, 0.1, 0.3, 0.5, 0.8] {
            let s = near_rim(radius, hole, inset, (3.0 + turn) * step);
            let names = names::names(OpKey(7), &s);
            let mut t = s.clone();
            let what = format!("{inset} in, {turn} of a step round");
            assert_eq!(loops(&mut t, &names), Ok(vec![]), "{what}");
            for k in 0..s.faces.len() {
                let Surface::Plane(_) = s.surfaces[s.faces[k].surface] else {
                    continue;
                };
                for l in 0..2 {
                    let mut t = s.clone();
                    reverse_loop(&mut t, k, l);
                    let changed = loops(&mut t, &names);
                    assert_eq!(changed, Ok(vec![names.faces[k]]), "{what}, loop {l}");
                    assert_eq!(format!("{t:?}"), format!("{s:?}"), "{what}, loop {l}");
                }
            }
        }
    }
    let b = disc_with_hole(0.1, 5e-4, 1.2e-3, 0.5 * step);
    let (h, _, report) = heal_ok(&plain(&b));
    assert_eq!((report.reversed, report.turned), (vec![], vec![]));
    assert_eq!(check::check_intersections(&h), []);
}

/// A loop so near another that no samples tell which side of it it is on
/// is refused, not turned by a guess; where the first samples read it as
/// the file has it, it stays.
#[test]
fn a_loop_too_near_another_to_place_is_uncertain() {
    let step = core::f64::consts::TAU / 16.0;
    // A micrometre from the rim of a plate 200 m across, under the finest
    // samples' sagitta.
    for (angle, told) in [(3.5 * step / 1024.0, false), (0.0, true)] {
        let s = near_rim(100.0, 1e-7, 1e-6, angle);
        let names = names::names(OpKey(7), &s);
        let end = (0..s.faces.len())
            .filter(|&k| matches!(s.surfaces[s.faces[k].surface], Surface::Plane(_)))
            .map(|k| names.faces[k])
            .next()
            .unwrap();
        let expected = if told {
            Ok(vec![])
        } else {
            Err(HealError::Uncertain { at: end }.into())
        };
        assert_eq!(loops(&mut s.clone(), &names), expected, "{angle}");
    }
}

/// Face `k` of a shape turned over: its sense and every loop reversed.
pub(crate) fn turn_face(s: &mut Shape, k: usize) {
    s.faces[k].sense = s.faces[k].sense.flipped();
    for l in 0..s.faces[k].loops.len() {
        if matches!(s.faces[k].loops[l], Loop::Edges(_)) {
            reverse_loop(s, k, l);
        }
    }
}

#[test]
fn faces_against_their_neighbours_are_turned_over() {
    let b = plate();
    let s = plain(&b);
    let names = names::names(OpKey(7), &s);
    // Every face but the least-named, one at a time.
    let least = (0..s.faces.len()).min_by_key(|&k| names.faces[k]).unwrap();
    for k in (0..s.faces.len()).filter(|&k| k != least) {
        let mut t = s.clone();
        turn_face(&mut t, k);
        let names = names::names(OpKey(7), &t);
        let (h, journal, report) = heal_ok(&t);
        assert_eq!(h.counts(), b.counts());
        assert_eq!(report.turned, [names.faces[k]]);
        assert!(journal.events().contains(&Event::Modified(names.faces[k])));
    }
}

/// A block 4 m on a side with a ball of radius 1 cut out of its middle.
fn hollow() -> Body {
    use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let outer = primitive::block(OpKey(1), 4.0, 4.0, 4.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let inner = primitive::sphere(OpKey(2), 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    boolean(
        OpKey(3),
        BooleanOp::Subtract,
        &outer,
        &[Tool {
            key: ToolKey(1),
            body: &inner,
            place: Rigid::translation(Vector3::new(2.0, 2.0, 2.0)),
        }],
    )
    .unwrap()
    .0
}

/// Two shapes as one, each keeping its own shells and solids.
fn joined(a: &Shape, b: &Shape) -> Shape {
    let mut s = a.clone();
    let (ns, nc, nc2) = (s.surfaces.len(), s.curves.len(), s.curves2.len());
    let (nv, ne, nf, nsh) = (
        s.vertices.len(),
        s.edges.len(),
        s.faces.len(),
        s.shells.len(),
    );
    s.surfaces.extend(b.surfaces.iter().cloned());
    s.curves.extend(b.curves.iter().cloned());
    s.curves2.extend(b.curves2.iter().cloned());
    s.vertices.extend(b.vertices.iter().copied());
    s.edges.extend(b.edges.iter().map(|e| Edge {
        curve: e.curve + nc,
        start: e.start + nv,
        end: e.end + nv,
        ..*e
    }));
    s.faces.extend(b.faces.iter().map(|f| {
        Face {
            surface: f.surface + ns,
            loops: f
                .loops
                .iter()
                .map(|l| match l {
                    Loop::Edges(list) => Loop::Edges(
                        list.iter()
                            .map(|u| Use {
                                edge: u.edge + ne,
                                pcurve: u.pcurve.map(|c| c + nc2),
                                ..*u
                            })
                            .collect(),
                    ),
                    Loop::Vertex(v) => Loop::Vertex(v + nv),
                })
                .collect(),
            ..f.clone()
        }
    }));
    s.shells.extend(b.shells.iter().map(|sh| Shell {
        faces: sh.faces.iter().map(|f| f + nf).collect(),
        closed: sh.closed,
    }));
    s.solids.extend(b.solids.iter().map(|so| Solid {
        outer: so.outer + nsh,
        voids: so.voids.iter().map(|v| v + nsh).collect(),
    }));
    s
}

#[test]
fn a_shell_inside_out_is_turned_over() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let mut s = plain(&b);
    for k in 0..s.faces.len() {
        turn_face(&mut s, k);
    }
    let names = names::names(OpKey(7), &s);
    let (h, _, report) = heal_ok(&s);
    assert_eq!(h.counts(), b.counts());
    let mut all = names.faces.clone();
    all.sort();
    assert_eq!(report.turned, all);
}

#[test]
fn a_cavity_facing_out_is_turned_into_it() {
    let b = hollow();
    let mut s = plain(&b);
    let ball = (0..s.faces.len())
        .find(|&k| matches!(s.surfaces[s.faces[k].surface], Surface::Sphere(_)))
        .unwrap();
    turn_face(&mut s, ball);
    let names = names::names(OpKey(7), &s);
    let (h, _, report) = heal_ok(&s);
    assert_eq!(h.counts(), b.counts());
    assert_eq!(report.turned, [names.faces[ball]]);
}

#[test]
fn cavities_follow_geometry_not_the_file() {
    let b = hollow();
    let s = plain(&b);
    let solid = s.solids[0].clone();
    // The cavity named the outer shell, and the shells as two solids.
    let mut swapped = s.clone();
    swapped.solids = vec![Solid {
        outer: solid.voids[0],
        voids: vec![solid.outer],
    }];
    let mut apart = s.clone();
    apart.solids = vec![
        Solid {
            outer: solid.outer,
            voids: vec![],
        },
        Solid {
            outer: solid.voids[0],
            voids: vec![],
        },
    ];
    for t in [swapped, apart] {
        let (h, _, report) = heal_ok(&t);
        assert_eq!(h.counts(), b.counts());
        assert_eq!(report.turned, []);
    }
}

#[test]
fn a_solid_in_a_cavity_is_a_solid_of_its_own() {
    let core = primitive::block(
        OpKey(4),
        0.4,
        0.4,
        0.4,
        &Rigid::translation(Vector3::new(1.8, 1.8, 1.8)),
    )
    .unwrap()
    .0;
    let s = joined(&plain(&hollow()), &plain(&core));
    let (h, _, _) = heal_ok(&s);
    // The outer void region, the hollow block and the core.
    assert_eq!(h.counts().regions, 3);
    assert_eq!(h.counts().shells, 3);
    let mut shells: Vec<usize> = h
        .regions()
        .skip(1)
        .map(|r| h.region_shells(r).count())
        .collect();
    shells.sort();
    assert_eq!(shells, [1, 2]);
}

#[test]
fn faces_that_overlap_are_refused() {
    // Two blocks stacked, one shell each: the top of the lower one lies
    // on the bottom of the upper one.
    let lower = primitive::block(OpKey(1), 1.0, 1.0, 1.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let upper = primitive::block(
        OpKey(2),
        1.0,
        1.0,
        1.0,
        &Rigid::translation(Vector3::new(0.0, 0.0, 1.0)),
    )
    .unwrap()
    .0;
    let s = joined(&plain(&lower), &plain(&upper));
    assert!(matches!(
        heal(OpKey(7), &s, &HealOptions::default()),
        Err(Error::InvalidHeal(HealError::FacesOverlap { .. }))
    ));
    // Side by side with a gap, they heal.
    let apart = primitive::block(
        OpKey(2),
        1.0,
        1.0,
        1.0,
        &Rigid::translation(Vector3::new(0.0, 0.0, 1.5)),
    )
    .unwrap()
    .0;
    heal_ok(&joined(&plain(&lower), &plain(&apart)));
}

#[test]
fn a_thin_solid_close_to_another_is_judged_on_a_finer_mesh() {
    // Issue #317: a plate 27 mm thick lying 3 mm above the floor of a
    // block's cubic cavity, a 4 m block. Every vertex of the plate is
    // within the first mesh's chord (a hundredth of the body) of the
    // cavity, so none decides whether the plate is inside it; a mesh an
    // eighth as coarse does: the plate is a solid of its own.
    use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let outer = primitive::block(OpKey(1), 4.0, 4.0, 4.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let room = primitive::block(OpKey(2), 2.0, 2.0, 2.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let hollow = boolean(
        OpKey(3),
        BooleanOp::Subtract,
        &outer,
        &[Tool {
            key: ToolKey(1),
            body: &room,
            place: Rigid::translation(Vector3::new(1.0, 1.0, 1.0)),
        }],
    )
    .unwrap()
    .0;
    let plate = primitive::block(
        OpKey(4),
        0.1,
        0.1,
        0.027,
        &Rigid::translation(Vector3::new(1.5, 1.5, 1.003)),
    )
    .unwrap()
    .0;
    let (h, _, _) = heal_ok(&joined(&plain(&hollow), &plain(&plate)));
    // The outer void region, the hollow block and the plate.
    assert_eq!(h.counts().regions, 3);
    assert_eq!(h.counts().shells, 3);
}

#[test]
fn shells_that_cross_are_refused() {
    let a = primitive::block(OpKey(1), 4.0, 4.0, 4.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let b = primitive::block(
        OpKey(2),
        4.0,
        4.0,
        4.0,
        &Rigid::translation(Vector3::new(2.0, 1.5, 1.3)),
    )
    .unwrap()
    .0;
    let s = joined(&plain(&a), &plain(&b));
    let r = heal(OpKey(7), &s, &HealOptions::default());
    assert!(
        matches!(r, Err(Error::InvalidHeal(HealError::ShellsCross { a, b })) if a < b),
        "{r:?}"
    );
}

#[test]
fn edges_off_their_faces_are_tightened_onto_them() {
    use crate::geom::{Circle, Line};
    use crate::topo::EntityId;
    let b = plate();
    let mut s = plain(&b);
    // The hole's rim 3 µm wide of the bore, and a straight edge 2 µm off
    // both its planes, its vertices left where they were.
    let rim = (0..s.edges.len())
        .find(|&e| matches!(s.curves[s.edges[e].curve], Curve::Circle(_)))
        .unwrap();
    let Curve::Circle(c) = s.curves[s.edges[rim].curve].clone() else {
        panic!()
    };
    let true_rim = Curve::Circle(c);
    s.curves.push(Curve::Circle(
        Circle::new(*c.frame(), c.radius() + 3e-6).unwrap(),
    ));
    s.edges[rim].curve = s.curves.len() - 1;
    let straight = (0..s.edges.len())
        .find(|&e| matches!(s.curves[s.edges[e].curve], Curve::Line(_)))
        .unwrap();
    let Curve::Line(l) = s.curves[s.edges[straight].curve].clone() else {
        panic!()
    };
    let true_line = Curve::Line(l);
    let off = l
        .dir()
        .get()
        .cross(Vector3::new(0.3, 0.5, 0.8))
        .normalize()
        .unwrap();
    s.curves.push(Curve::Line(
        Line::new(l.origin() + off.get() * 2e-6, l.dir().get()).unwrap(),
    ));
    s.edges[straight].curve = s.curves.len() - 1;
    let names = names::names(OpKey(7), &s);
    let (h, journal, report) = heal_ok(&s);
    let mut want = vec![names.edges[rim], names.edges[straight]];
    want.sort();
    assert_eq!(report.tightened, want);
    for (g, truth) in [(rim, &true_rim), (straight, &true_line)] {
        let EntityId::Edge(e) = built(&h, names.edges[g]) else {
            panic!()
        };
        let edge = &h.edges[e];
        let [t0, t1] = edge.interval;
        for i in 0..=8 {
            let p = h.curves[edge.curve].point(t0 + (t1 - t0) * i as f64 / 8.0);
            assert!(truth.distance(p) <= 1e-9, "{}", truth.distance(p));
        }
        assert!(edge.tolerance.get() <= 1e-7, "{}", edge.tolerance.get());
        assert!(journal.events().contains(&Event::Modified(names.edges[g])));
    }
}

#[test]
fn an_edge_shorter_than_its_tolerance_is_collapsed() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let mut s = plain(&b);
    // Edge 0 cut 50 nm before its end, the short piece with a tolerance
    // of 100 nm.
    let e0 = s.edges[0];
    let cut = e0.interval[1] - 5e-8;
    let vn = s.vertices.len();
    s.vertices.push(Vertex {
        point: s.curves[e0.curve].point(cut),
        tolerance: 0.0,
        seam: false,
    });
    s.edges[0].interval = [e0.interval[0], cut];
    s.edges[0].end = vn;
    let short = s.edges.len();
    s.edges.push(Edge {
        interval: [cut, e0.interval[1]],
        start: vn,
        tolerance: 1e-7,
        ..e0
    });
    for f in &mut s.faces {
        for l in &mut f.loops {
            let Loop::Edges(list) = l else { continue };
            let Some(i) = list.iter().position(|u| u.edge == 0) else {
                continue;
            };
            let u = list[i];
            let piece = Use { edge: short, ..u };
            match u.sense {
                Sense::Forward => list.insert(i + 1, piece),
                Sense::Reversed => list.insert(i, piece),
            }
        }
    }
    let names = names::names(OpKey(7), &s);
    let (h, journal, report) = heal_ok(&s);
    assert_eq!(h.counts(), b.counts());
    assert_eq!(report.collapsed, [names.edges[short]]);
    assert_eq!(report.merged.len(), 1);
    assert!(
        journal
            .events()
            .contains(&Event::Deleted(names.edges[short]))
    );
    let mut joined = vec![names.vertices[vn], names.vertices[e0.end]];
    joined.sort();
    assert!(journal.events().contains(&Event::Merged {
        parents: joined,
        child: report.merged[0],
    }));
}

#[test]
fn a_sliver_narrower_than_its_tolerance_is_collapsed() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = plain(&b);
    // The faces either side of edge 0, and how the first runs it.
    let mut by: Vec<(usize, Sense)> = Vec::new();
    for (k, f) in s.faces.iter().enumerate() {
        for l in &f.loops {
            if let Loop::Edges(list) = l
                && let Some(u) = list.iter().find(|u| u.edge == 0)
            {
                by.push((k, u.sense));
            }
        }
    }
    let [(f1, s1), (f2, _)] = by[..] else {
        panic!()
    };
    // A copy of edge 0 50 nm out in the first face's plane, used by the
    // second face, and a sliver on the first face's plane between them,
    // with tolerances of 100 nm.
    let p1 = &s.surfaces[s.faces[f1].surface];
    assert!(matches!(p1, Surface::Plane(_)));
    let Curve::Line(l) = s.curves[s.edges[0].curve] else {
        panic!()
    };
    let n1 = p1.frame().unwrap().z().get();
    let mut out = l.dir().get().cross(n1);
    if (s.vertices[s.edges[0].start].point - crate::geom::Point3::new(0.5, 1.0, 1.5)).dot(out) < 0.0
    {
        out = -out;
    }
    s.curves
        .push(s.curves[s.edges[0].curve].transformed(&Rigid::translation(out * 5e-8)));
    let copy = s.edges.len();
    s.edges.push(Edge {
        curve: s.curves.len() - 1,
        tolerance: 1e-7,
        ..s.edges[0]
    });
    s.edges[0].tolerance = 1e-7;
    for l in &mut s.faces[f2].loops {
        if let Loop::Edges(list) = l {
            for u in list.iter_mut().filter(|u| u.edge == 0) {
                u.edge = copy;
            }
        }
    }
    let sliver = s.faces.len();
    s.faces.push(Face {
        loops: vec![Loop::Edges(vec![
            Use {
                edge: 0,
                sense: s1.flipped(),
                pcurve: None,
            },
            Use {
                edge: copy,
                sense: s1,
                pcurve: None,
            },
        ])],
        ..s.faces[f1].clone()
    });
    s.shells[0].faces.push(sliver);
    let names = names::names(OpKey(7), &s);
    let (h, journal, report) = heal_ok(&s);
    assert_eq!(h.counts(), b.counts());
    assert_eq!(report.collapsed, [names.faces[sliver]]);
    assert!(
        journal
            .events()
            .contains(&Event::Deleted(names.faces[sliver]))
    );
    let mut joined = vec![names.edges[0], names.edges[copy]];
    joined.sort();
    assert!(journal.events().iter().any(
        |e| matches!(e, Event::Merged { parents, child } if *parents == joined && report.sewn.contains(child))
    ));
}

#[test]
fn a_sliver_of_two_edges_along_one_line_is_collapsed() {
    // Issue #449: a file's face bounded by two edges along one line, from
    // one vertex to the other and back, has no area, so its loop's
    // direction can't be read; it fixes no region and must reach
    // collapsing, which takes it out, rather than be refused uncertain.
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = plain(&b);
    let mut by: Vec<(usize, Sense)> = Vec::new();
    for (k, f) in s.faces.iter().enumerate() {
        for l in &f.loops {
            if let Loop::Edges(list) = l
                && let Some(u) = list.iter().find(|u| u.edge == 0)
            {
                by.push((k, u.sense));
            }
        }
    }
    let [(f1, s1), (f2, _)] = by[..] else {
        panic!()
    };
    // The copy runs along the same line the other way, as the file has it.
    let Curve::Line(l) = s.curves[s.edges[0].curve] else {
        panic!()
    };
    let [t0, t1] = s.edges[0].interval;
    let back = crate::geom::Line::new(l.origin() + l.dir().get() * t1, -l.dir().get()).unwrap();
    s.curves.push(Curve::Line(back));
    let copy = s.edges.len();
    s.edges.push(Edge {
        curve: s.curves.len() - 1,
        start: s.edges[0].end,
        end: s.edges[0].start,
        interval: [0.0, t1 - t0],
        ..s.edges[0]
    });
    for l in &mut s.faces[f2].loops {
        if let Loop::Edges(list) = l {
            for u in list.iter_mut().filter(|u| u.edge == 0) {
                u.edge = copy;
                u.sense = u.sense.flipped();
            }
        }
    }
    let sliver = s.faces.len();
    s.faces.push(Face {
        loops: vec![Loop::Edges(vec![
            Use {
                edge: 0,
                sense: s1.flipped(),
                pcurve: None,
            },
            Use {
                edge: copy,
                sense: s1.flipped(),
                pcurve: None,
            },
        ])],
        ..s.faces[f1].clone()
    });
    s.shells[0].faces.push(sliver);
    let names = names::names(OpKey(7), &s);
    let (h, _, report) = heal_ok(&s);
    assert_eq!(h.counts(), b.counts());
    assert_eq!(report.collapsed, [names.faces[sliver]]);
}

#[test]
fn a_sliver_wider_than_its_tolerance_is_refused() {
    use crate::geom::{Ellipse, Frame};
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let mut s = plain(&b);
    let mut by: Vec<(usize, Sense)> = Vec::new();
    for (k, f) in s.faces.iter().enumerate() {
        for l in &f.loops {
            if let Loop::Edges(list) = l
                && let Some(u) = list.iter().find(|u| u.edge == 0)
            {
                by.push((k, u.sense));
            }
        }
    }
    let [(_, s1), (f2, _)] = by[..] else { panic!() };
    // An arc in the second face's plane between edge 0's ends, bulging
    // 5 µm out of the block, used by the second face, and a sliver on
    // that plane between it and edge 0: coplanar, so nothing tightens it.
    let n2 = s.surfaces[s.faces[f2].surface].frame().unwrap().z().get();
    let (a, z) = (
        s.vertices[s.edges[0].start].point,
        s.vertices[s.edges[0].end].point,
    );
    let half = (z - a) * 0.5;
    let mid = a + half;
    let mut u = half.normalize().unwrap().get().cross(n2);
    if (mid - crate::geom::Point3::new(0.5, 1.0, 1.5)).dot(u) < 0.0 {
        u = -u;
    }
    // Half an ellipse: its major axis the edge, its minor the bulge.
    let x = (a - mid).normalize().unwrap();
    let frame = Frame::new(mid, x.get().cross(u), x.get()).unwrap();
    let arc = Ellipse::new(frame, half.length(), 5e-6).unwrap();
    let end = std::f64::consts::PI;
    s.curves.push(Curve::Ellipse(arc));
    let copy = s.edges.len();
    s.edges.push(Edge {
        curve: s.curves.len() - 1,
        interval: [0.0, end],
        tolerance: 1e-7,
        ..s.edges[0]
    });
    s.edges[0].tolerance = 1e-7;
    for l in &mut s.faces[f2].loops {
        if let Loop::Edges(list) = l {
            for u in list.iter_mut().filter(|u| u.edge == 0) {
                u.edge = copy;
            }
        }
    }
    let sliver = s.faces.len();
    s.faces.push(Face {
        loops: vec![Loop::Edges(vec![
            Use {
                edge: 0,
                sense: s1.flipped(),
                pcurve: None,
            },
            Use {
                edge: copy,
                sense: s1,
                pcurve: None,
            },
        ])],
        ..s.faces[f2].clone()
    });
    s.shells[0].faces.push(sliver);
    let names = names::names(OpKey(7), &s);
    let r = heal(OpKey(7), &s, &HealOptions::default());
    assert_eq!(
        r.err(),
        Some(
            HealError::SliverTooWide {
                face: names.faces[sliver]
            }
            .into()
        )
    );
}

#[test]
fn a_cone_halved_through_its_apex_is_cut_open() {
    // A triangle on the axis turned half a turn: the cone side is a lune
    // between two rulings meeting at the apex. The apex's angle is no
    // angle at all, so the loop must still read as the half turn it
    // bounds, not as a hole round the whole cone (issue #146,
    // nist_ctc_04's and nist_ctc_05's countersinks).
    use crate::geom::{Axis, Curve2, Line2, Point2, Point3};
    use crate::sweep::{Loop as Ring, LoopKey, Profile, Segment, SegmentKey, ValidProfile};
    let pts = [(0.0, 0.0), (0.01, 0.0), (0.0, 0.02)];
    let segments = (0..3)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % 3]);
            let (a, b) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
            Segment {
                key: SegmentKey(i as u128 + 1),
                curve: Curve2::Line2(Line2::through(a, b).unwrap()),
                t0: 0.0,
                t1: a.distance(b),
            }
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: crate::geom::Frame::WORLD,
        loops: vec![Ring {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    let axis = Axis::new(Point3::ORIGIN, crate::geom::Frame::WORLD.y().get()).unwrap();
    for (start, end) in [(0.0, core::f64::consts::PI), (1.0, 4.5)] {
        let half = crate::sweep::revolve(OpKey(1), &profile, axis, start, end)
            .unwrap()
            .0
            .transformed(&tilted())
            .unwrap();
        assert!(
            half.faces()
                .any(|f| matches!(half.surfaces[half.faces[f].surface], Surface::Cone(_)))
        );
        let s = seamed(&half, 1e-7).unwrap();
        // The lune needs no seam: no edge is used twice.
        let cone = s
            .faces
            .iter()
            .find(|f| matches!(s.surfaces[f.surface], Surface::Cone(_)))
            .unwrap();
        let [Loop::Edges(uses)] = &cone.loops[..] else {
            panic!("one loop of edges")
        };
        assert_eq!(uses.len(), 3);
        assert!(
            uses.iter()
                .all(|u| uses.iter().filter(|w| w.edge == u.edge).count() == 1)
        );
        // Healing tightens the rulings to the planes' sections (their
        // distance from the cone near its apex is bounded loosely), so
        // their bits may move; the topology doesn't.
        let (h, _, _) = heal_ok(&s);
        assert_eq!(h.counts(), half.counts());
    }
}

#[test]
fn a_thin_lens_on_a_surface_of_its_own_is_the_models() {
    // A disk notched at its rim by a rod reaching 80 µm into it from
    // below to half its height: the rod's cap leaves a lens on a plane
    // of its own, between the rod's circle and the disk's side, 80 µm
    // wide (under the 100 µm cap). It is the model's: it goes through
    // STEP's seams and heals to the same body (issue #201).
    use crate::boolean::{BooleanOp, Tool, ToolKey, boolean};
    let k = OpKey(1);
    let disk = primitive::cylinder(k, 0.01, 0.002, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let rod = primitive::cylinder(OpKey(2), 0.002, 0.003, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools = [Tool {
        key: ToolKey(1),
        body: &rod,
        place: Rigid::translation(Vector3::new(0.01 + 0.002 - 8e-5, 0.0, -0.002)),
    }];
    let notched = boolean(OpKey(3), BooleanOp::Subtract, &disk, &tools)
        .unwrap()
        .0;
    // Faces of one loop of two edges: the lens, and the disk's bottom
    // round its notch.
    let two = notched
        .faces()
        .filter(|&f| {
            let loops: Vec<_> = notched.face_loops(f).collect();
            loops.len() == 1 && notched.loop_fins(loops[0]).count() == 2
        })
        .count();
    assert_eq!(two, 2);
    round_trip(&notched);
}

#[test]
fn tightening_can_be_turned_off_keeping_the_gap_a_tolerance() {
    use crate::geom::{Circle, Curve};
    use crate::topo::EntityId;
    let b = primitive::cylinder(OpKey(1), 1.0, 2.0, &tilted())
        .unwrap()
        .0;
    let mut s = plain(&b);
    // One rim 2 µm wider than the cylinder, as in
    // `gaps_on_analytic_surfaces_are_certified_tightly`.
    let rim = (0..s.edges.len())
        .find(|&e| matches!(s.curves[s.edges[e].curve], Curve::Circle(_)))
        .unwrap();
    let Curve::Circle(c) = &s.curves[s.edges[rim].curve] else {
        panic!()
    };
    let wider = Circle::new(*c.frame(), c.radius() + 2e-6).unwrap();
    s.curves.push(Curve::Circle(wider));
    s.edges[rim].curve = s.curves.len() - 1;
    let names = names::names(OpKey(7), &s);
    let off = HealOptions {
        tighten: false,
        ..HealOptions::default()
    };
    assert!(HealOptions::default().tighten);
    assert_eq!(
        HealOptions::default().tolerance_cap,
        crate::tol::TOLERANCE_CAP
    );
    let (h, _, report) = heal(OpKey(7), &s, &off).unwrap();
    assert_eq!(check::check(&h), []);
    assert_eq!(report.tightened, []);
    let EntityId::Edge(e) = built(&h, names.edges[rim]) else {
        panic!()
    };
    let t = h.edges[e].tolerance.get();
    assert!(t >= 2e-6, "{t}");
}

/// `s` without face `k`: its edges are left free where it bounded them.
fn without_face(s: &Shape, k: usize) -> Shape {
    let mut t = s.clone();
    t.faces.remove(k);
    for sh in &mut t.shells {
        sh.faces.retain(|&f| f != k);
        for f in &mut sh.faces {
            if *f > k {
                *f -= 1;
            }
        }
    }
    t
}

/// `s` with its solids' shells given as surfaces instead, as a
/// `SHELL_BASED_SURFACE_MODEL` gives them.
fn as_surfaces(s: &Shape) -> Shape {
    let mut t = s.clone();
    t.sheets = t.solids.iter().map(|so| so.outer).collect();
    t.solids.clear();
    t
}

fn sheets() -> HealOptions {
    HealOptions {
        open: Open::Sheet,
        ..HealOptions::default()
    }
}

#[test]
fn an_open_box_is_refused_unless_sheets_are_asked_for() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let open = as_surfaces(&without_face(&plain(&b), 0));
    let refused = |r: Result<(Body, Journal, HealReport), Error>| match r {
        Err(Error::InvalidHeal(HealError::OpenShell { free_edges })) => free_edges.len(),
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(heal(OpKey(7), &open, &HealOptions::default())), 4);
    let (h, journal, report) = heal(OpKey(7), &open, &sheets()).unwrap();
    assert_eq!(check::check(&h), []);
    assert_eq!(h.kind(), crate::topo::BodyKind::Sheet);
    assert_eq!(h.faces().count(), 5);
    assert_eq!(report.laminar.len(), 4);
    assert!(report.laminar.iter().all(|&n| {
        let Some(crate::topo::EntityId::Edge(e)) = h.by_name(n) else {
            return false;
        };
        h.is_laminar(e)
    }));
    // Every entity is created, with its import name.
    assert_eq!(journal.events().len(), 5 + 12 + 8);
    // Its area is the box's, 22, less the face taken away.
    let first = b.faces().next().unwrap();
    let gone = match crate::measure::properties(&b, crate::measure::Entity::Face(first)) {
        Ok(crate::measure::Properties::Face { area, .. }) => area.value(),
        other => panic!("{other:?}"),
    };
    let area = match crate::measure::properties(&h, crate::measure::Entity::Body) {
        Ok(crate::measure::Properties::Sheet { area }) => area.value(),
        other => panic!("{other:?}"),
    };
    assert!((area - (22.0 - gone)).abs() < 1e-9, "{area} {gone}");
}

#[test]
fn a_solid_that_does_not_close_is_refused_whatever_the_option() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let open = without_face(&plain(&b), 0);
    for options in [HealOptions::default(), sheets()] {
        match heal(OpKey(7), &open, &options) {
            Err(Error::InvalidHeal(HealError::OpenShell { free_edges })) => {
                assert_eq!(free_edges.len(), 4);
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn surfaces_are_sewn_into_a_sheet_and_a_closed_one_stays_a_sheet() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    // Five faces each with their own edges, sewn into an open box.
    let open = as_surfaces(&unshared(&without_face(&plain(&b), 0), 2e-7));
    let (h, _, report) = heal(OpKey(7), &open, &sheets()).unwrap();
    assert_eq!(check::check(&h), []);
    assert_eq!(h.kind(), crate::topo::BodyKind::Sheet);
    assert_eq!((report.sewn.len(), report.laminar.len()), (8, 4));
    // All six: a closed sheet, not a solid, since the file says surfaces.
    let closed = as_surfaces(&plain(&b));
    let (h, _, report) = heal(OpKey(7), &closed, &sheets()).unwrap();
    assert_eq!(check::check(&h), []);
    assert_eq!(h.kind(), crate::topo::BodyKind::Sheet);
    assert!(report.laminar.is_empty());
    // Refused, surfaces are healed as solids, as they always were.
    let (h, _, _) = heal(OpKey(7), &closed, &HealOptions::default()).unwrap();
    assert_eq!(h.kind(), crate::topo::BodyKind::Solid);
    assert_eq!(
        h.dump(),
        heal(OpKey(7), &plain(&b), &HealOptions::default())
            .unwrap()
            .0
            .dump()
    );
}

#[test]
fn a_solid_beside_a_sheet_is_a_mixed_shape() {
    let b = primitive::block(OpKey(1), 1.0, 2.0, 3.0, &tilted())
        .unwrap()
        .0;
    let far = primitive::block(
        OpKey(2),
        1.0,
        1.0,
        1.0,
        &Rigid::translation(Vector3::new(9.0, 0.0, 0.0)),
    )
    .unwrap()
    .0;
    let mut s = plain(&b);
    let t = as_surfaces(&without_face(&plain(&far), 0));
    // The sheet's entities after the solid's.
    let (nv, ne, nf, ns, nc, nsu) = (
        s.vertices.len(),
        s.edges.len(),
        s.faces.len(),
        s.shells.len(),
        s.curves.len(),
        s.surfaces.len(),
    );
    s.vertices.extend(t.vertices.iter().copied());
    s.curves.extend(t.curves.iter().cloned());
    s.surfaces.extend(t.surfaces.iter().cloned());
    for e in &t.edges {
        s.edges.push(Edge {
            curve: e.curve + nc,
            start: e.start + nv,
            end: e.end + nv,
            ..*e
        });
    }
    for f in &t.faces {
        let mut f = f.clone();
        f.surface += nsu;
        for l in &mut f.loops {
            match l {
                Loop::Vertex(v) => *v += nv,
                Loop::Edges(uses) => {
                    for u in uses {
                        u.edge += ne;
                    }
                }
            }
        }
        s.faces.push(f);
    }
    for sh in &t.shells {
        s.shells.push(Shell {
            faces: sh.faces.iter().map(|f| f + nf).collect(),
            closed: sh.closed,
        });
    }
    s.sheets = t.sheets.iter().map(|x| x + ns).collect();
    assert!(matches!(
        heal(OpKey(7), &s, &sheets()),
        Err(Error::InvalidHeal(HealError::MixedShape { .. }))
    ));
    // Refused, the sheet is an open shell as before.
    assert!(matches!(
        heal(OpKey(7), &s, &HealOptions::default()),
        Err(Error::InvalidHeal(HealError::OpenShell { .. }))
    ));
}

/// A band between two helices of nine and a bit turns on a cylinder (the
/// owner's coil, issue #473): its loop runs counterclockwise in the
/// cylinder's parameters, and stays as it is. Read at 16 samples a use,
/// each a turn and a bit, unwrapped as a small step backwards, it ran
/// clockwise, healing reversed it, and the face's mesh then had no region
/// (shell facing ended `Uncertain`).
#[test]
fn a_band_between_helices_of_many_turns_keeps_its_loop() {
    use crate::geom::{Cylinder, Frame, Hand, Helix, Line, Point3};
    use std::sync::Arc;
    let mm = 1e-3;
    let (r, pitch, turns, h) = (1.0 * mm, 0.25 * mm, 9.4, 0.2 * mm);
    let z = Vector3::new(0.0, 0.0, 1.0);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let helix = |lift: f64| {
        let frame = Frame::new(Point3::new(0.0, 0.0, lift), z, x).unwrap();
        let (n, _) = Helix {
            frame,
            radius: r,
            pitch,
            taper: 0.0,
            turns,
            hand: Hand::Right,
        }
        .to_nurbs(1e-9)
        .unwrap();
        Curve::Nurbs(Arc::new(n))
    };
    let (low, high) = (helix(0.0), helix(h));
    let end = core::f64::consts::TAU * turns;
    let (a0, a1, b0, b1) = (
        low.point(0.0),
        low.point(end),
        high.point(0.0),
        high.point(end),
    );
    let cylinder = Cylinder::new(Frame::new(Point3::ORIGIN, z, x).unwrap(), r).unwrap();
    let vertex = |point| Vertex {
        point,
        tolerance: 0.0,
        seam: false,
    };
    let edge = |curve, interval, start, end| Edge {
        curve,
        interval,
        start,
        end,
        tolerance: 0.0,
    };
    let use_ = |edge, sense| Use {
        edge,
        sense,
        pcurve: None,
    };
    let mut s = Shape {
        surfaces: vec![Surface::Cylinder(cylinder)],
        curves: vec![
            low,
            high,
            Curve::Line(Line::through(a1, b1).unwrap()),
            Curve::Line(Line::through(b0, a0).unwrap()),
        ],
        curves2: vec![],
        vertices: vec![vertex(a0), vertex(a1), vertex(b1), vertex(b0)],
        edges: vec![
            edge(0, [0.0, end], 0, 1),
            edge(1, [0.0, end], 3, 2),
            edge(2, [0.0, h], 1, 2),
            edge(3, [0.0, h], 3, 0),
        ],
        faces: vec![Face {
            surface: 0,
            sense: Sense::Forward,
            loops: vec![Loop::Edges(vec![
                use_(0, Sense::Forward),
                use_(2, Sense::Forward),
                use_(1, Sense::Reversed),
                use_(3, Sense::Forward),
            ])],
            tolerance: 0.0,
        }],
        shells: vec![Shell {
            faces: vec![0],
            closed: false,
        }],
        solids: vec![],
        sheets: vec![0],
    };
    let names = names::names(OpKey(7), &s);
    assert_eq!(loops(&mut s, &names).unwrap(), []);
    // Run the other way round, it is reversed.
    reverse_loop(&mut s, 0, 0);
    assert_eq!(loops(&mut s, &names).unwrap(), [names.faces[0]]);
}

/// Faces meeting at under a tenth of a radian along an edge leave it
/// tolerated, where faces meeting at a right angle still tighten theirs.
/// Spline faces of Altium's and ST's board exports meeting at 1° to 4°
/// spent 20 to 470 s an edge tracing their intersection, and none was
/// tightened (issues #279, #434). Here: a cube's edge chamfered 0.5
/// along one face and 0.025 along the other, its rails then moved 2 µm
/// off their faces. The rail on the first face meets it at 2.9° (a sine
/// of 0.05), the one on the second at 87°.
#[test]
fn nearly_tangent_faces_leave_their_edge_tolerated() {
    use crate::blend::tests::{block, edge_of, face_name};
    use crate::blend::{BlendKind, Chamfer, EdgeBlend, blend};
    use crate::geom::Line;
    use crate::name::FaceRole;
    let b = block();
    let (b, _) = blend(
        OpKey(3),
        &b,
        &[EdgeBlend {
            edge: edge_of(&b, FaceRole::PlusX, FaceRole::PlusZ),
            kind: BlendKind::Chamfer(Chamfer::Distances {
                first: 0.5,
                second: 0.025,
                first_face: face_name(FaceRole::PlusX),
            }),
        }],
    )
    .unwrap();
    let mut s = plain(&b);
    // The two rails: the chamfer's edges with the faces it was cut from.
    let normal = |k: usize| match &s.surfaces[s.faces[k].surface] {
        Surface::Plane(p) => p.frame().z().get(),
        _ => panic!("a plane"),
    };
    let mut faces: Vec<Vec<usize>> = vec![Vec::new(); s.edges.len()];
    for (k, f) in s.faces.iter().enumerate() {
        for l in &f.loops {
            if let Loop::Edges(uses) = l {
                for u in uses {
                    faces[u.edge].push(k);
                }
            }
        }
    }
    let sine = |g: usize| normal(faces[g][0]).cross(normal(faces[g][1])).length();
    let shallow = (0..s.edges.len())
        .find(|&g| (0.04..0.06).contains(&sine(g)))
        .unwrap();
    let steep = (0..s.edges.len())
        .find(|&g| (0.99..0.9999).contains(&sine(g)))
        .unwrap();
    for g in [shallow, steep] {
        let Curve::Line(l) = s.curves[s.edges[g].curve].clone() else {
            panic!("a line")
        };
        let off = normal(faces[g][0]) + normal(faces[g][1]);
        s.curves.push(Curve::Line(
            Line::new(
                l.origin() + off.normalize().unwrap().get() * 2e-6,
                l.dir().get(),
            )
            .unwrap(),
        ));
        s.edges[g].curve = s.curves.len() - 1;
    }
    let names = names::names(OpKey(7), &s);
    let (h, _, report) = heal_ok(&s);
    assert_eq!(report.tightened, [names.edges[steep]]);
    let crate::topo::EntityId::Edge(e) = built(&h, names.edges[shallow]) else {
        panic!()
    };
    let t = h.edges[e].tolerance.get();
    assert!(t >= 1.9e-6, "{t}");
}

/// An edge along a bounded domain edge of spline faces is tolerated
/// without being traced: the faces meet along their domain edges, where
/// no trace certifies a crossing, so the intersector traced the whole box
/// and then the surfaces carried past their edges, seconds to minutes an
/// edge (the race's sewn bodies, the Switchwire's threaded inserts:
/// issues #394, #239), and none of those was tightened in the end. Here:
/// a block whose faces are flat spline patches over exactly their
/// rectangles, one edge moved 2 µm off both. This one the carried
/// surfaces did tighten, cheaply; it is tolerated now, as the rule says.
#[test]
fn an_edge_along_spline_domain_edges_is_tolerated_untraced() {
    use crate::blend::tests::block;
    use crate::geom::Line;
    use crate::work::Work;
    let mut s = plain(&block());
    for k in 0..s.faces.len() {
        let surface = s.surfaces[s.faces[k].surface].clone();
        let mut corners = Vec::new();
        for l in &s.faces[k].loops {
            if let Loop::Edges(uses) = l {
                for u in uses {
                    let e = &s.edges[u.edge];
                    for v in [e.start, e.end] {
                        corners.push(surface.project(s.vertices[v].point).param);
                    }
                }
            }
        }
        let lo = |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(f64::INFINITY, f64::min);
        let hi =
            |f: fn(&(f64, f64)) -> f64| corners.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
        let rect = [[lo(|p| p.0), hi(|p| p.0)], [lo(|p| p.1), hi(|p| p.1)]];
        let (n, _) = surface.to_nurbs(rect).unwrap();
        s.surfaces.push(Surface::Nurbs(std::sync::Arc::new(n)));
        s.faces[k].surface = s.surfaces.len() - 1;
    }
    let g = (0..s.edges.len())
        .find(|&e| matches!(s.curves[s.edges[e].curve], Curve::Line(_)))
        .unwrap();
    let Curve::Line(l) = s.curves[s.edges[g].curve].clone() else {
        panic!("a line")
    };
    let off = l
        .dir()
        .get()
        .cross(Vector3::new(0.3, 0.5, 0.8))
        .normalize()
        .unwrap();
    s.curves.push(Curve::Line(
        Line::new(l.origin() + off.get() * 2e-6, l.dir().get()).unwrap(),
    ));
    s.edges[g].curve = s.curves.len() - 1;
    let names = names::names(OpKey(7), &s);
    let work = Work::unlimited();
    let (h, _, report) = heal_with(OpKey(7), &s, &HealOptions::default(), &work).unwrap();
    assert_eq!(check::check(&h), []);
    assert_eq!(report.tightened, []);
    let crate::topo::EntityId::Edge(e) = built(&h, names.edges[g]) else {
        panic!()
    };
    let t = h.edges[e].tolerance.get();
    assert!(t >= 1.9e-6, "{t}");
    // Judging it (gaps, normals, feet) and the rest of healing only.
    assert!(work.spent() < 600, "{}", work.spent());
}

/// #813: a heal recorded under one key, its names derived again under
/// another ([`crate::name::record`]), names a body exactly as healing
/// under that other key does wherever the two make the same choices
/// (seamed primitives: merges, unseams, poles; plain ones), and where
/// ties broke otherwise still gives every one of its names.
#[test]
fn names_derived_again_under_another_key_are_that_keys() {
    use crate::name::record::recording;
    let t = tilted();
    let k = OpKey(1);
    let (from, to) = (OpKey(41), OpKey(42));
    let mut same = 0;
    for b in [
        primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap().0,
        primitive::cylinder(k, 1.0, 2.0, &t).unwrap().0,
        primitive::cone(k, 1.0, 2.0, &t).unwrap().0,
        primitive::sphere(k, 1.0, &t).unwrap().0,
        primitive::torus(k, 2.0, 0.5, &t).unwrap().0,
    ] {
        for s in [plain(&b), seamed(&b, 1e-7).unwrap()] {
            let (a, d) = recording(|| heal(from, &s, &HealOptions::default()).unwrap());
            let want = heal(to, &s, &HealOptions::default()).unwrap();
            let memo = std::cell::RefCell::new(BTreeMap::new());
            let map = |n| d.rekey(from, to, n, &mut memo.borrow_mut());
            if a.0.dump_unnamed() != want.0.dump_unnamed() {
                // Other choices (4 of 10 here, 6 apart).
                let named = |x: &Body| -> std::collections::BTreeSet<Name> {
                    x.faces()
                        .map(|f| x.face(f).unwrap().name)
                        .chain(x.edges().map(|e| x.edge(e).unwrap().name))
                        .chain(x.vertices().map(|v| x.vertex(v).unwrap().name))
                        .collect()
                };
                // Ties broken otherwise order and turn the same entities:
                // every name is still the other key's.
                assert_eq!(named(&a.0.renamed(map).unwrap()), named(&want.0));
                continue;
            }
            same += 1;
            let got = a.0.renamed(map).unwrap();
            assert_eq!(got.dump(), want.0.dump(), "{}", b.dump());
            let journal = a.1.renamed(map);
            assert_eq!(journal, want.1);
        }
    }
    // Under the neutral key every tie is broken alike (plan 25.C): all ten.
    assert_eq!(same, 10, "{same} of 10 healed alike");
}

/// #1824 (ryukei 36.D): a heal runs under the neutral key, and no recipe
/// it leaves names that key (heals record none of their own today; a
/// recipe they keep is the input's, under the input's key).
#[test]
fn a_heals_recipes_are_never_neutral() {
    let t = tilted();
    let k = OpKey(1);
    for b in [
        primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap().0,
        primitive::cylinder(k, 1.0, 2.0, &t).unwrap().0,
        primitive::torus(k, 2.0, 0.5, &t).unwrap().0,
    ] {
        for s in [plain(&b), seamed(&b, 1e-7).unwrap()] {
            let (h, _, _) = heal(OpKey(0x36d3), &s, &HealOptions::default()).unwrap();
            let names = h
                .faces()
                .map(|f| h.face(f).unwrap().name)
                .chain(h.edges().map(|e| h.edge(e).unwrap().name))
                .chain(h.vertices().map(|v| h.vertex(v).unwrap().name));
            for n in names {
                if let Some(r) = h.recipe(n) {
                    assert!(!r.contains("6e657574"), "{n}: {r}");
                }
            }
        }
    }
}
