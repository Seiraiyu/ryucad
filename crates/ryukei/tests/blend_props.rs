//! Blends on seeded random primitives: random boxes, cylinders and
//! frustums, placed anywhere, with random edges blended by random
//! fillets and chamfers, some meeting at a corner. Every result is a
//! typed refusal or a body that
//! passes the checker and meshes without faults, enclosing less than the
//! body it came from (every edge here is convex) and more than the body
//! less the corners its edges cut; one thread and many give the same
//! bits. Refusals for overflow are expected (the sizes run large);
//! others must stay rare. Blending and meshing many bodies is slow in a
//! debug build, so this runs in release only (`cargo test -p ryukei
//! --release --test blend_props`).

use ryukei::blend::{BlendKind, Chamfer, EdgeBlend, blend};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Curve, Rigid, Vector3};
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::{Body, EdgeId};
use ryukei::{BlendError, Error};
use ryukei_testkit::Lcg;
use std::f64::consts::PI;

fn volume(b: &Body) -> f64 {
    let m = tessellate(b, &MeshParams::new(1e-4, 0.2)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(b, &m).unwrap();
    m.welded_triangles()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

/// A random placement within a few units of the origin.
fn place(g: &mut Lcg) -> Rigid {
    let axis = loop {
        let v = Vector3::new(
            g.next_f64(-1.0, 1.0),
            g.next_f64(-1.0, 1.0),
            g.next_f64(-1.0, 1.0),
        );
        if v.length() > 0.2 {
            break v.normalize().unwrap();
        }
    };
    let t = Vector3::new(
        g.next_f64(-3.0, 3.0),
        g.next_f64(-3.0, 3.0),
        g.next_f64(-3.0, 3.0),
    );
    Rigid::translation(t).then_after(&Rigid::rotation(axis, g.next_f64(0.0, PI)))
}

/// A random primitive and its smallest dimension.
fn body(g: &mut Lcg) -> (Body, f64) {
    let at = place(g);
    match g.next_u64() % 3 {
        0 => {
            let d = [0, 1, 2].map(|_| g.next_f64(0.5, 2.0));
            let b = primitive::block(OpKey(1), d[0], d[1], d[2], &at).unwrap().0;
            (b, d[0].min(d[1]).min(d[2]))
        }
        1 => {
            let (r, h) = (g.next_f64(0.4, 1.2), g.next_f64(0.4, 2.0));
            let b = primitive::cylinder(OpKey(1), r, h, &at).unwrap().0;
            (b, r.min(h))
        }
        _ => {
            let (r0, r1, h) = (
                g.next_f64(0.6, 1.2),
                g.next_f64(0.3, 0.5),
                g.next_f64(0.5, 1.5),
            );
            let b = primitive::frustum(OpKey(1), r0, r1, h, &at).unwrap().0;
            (b, r1.min(h))
        }
    }
}

/// One edge, or two: half the time sharing no vertex, a quarter of the
/// time meeting at a corner, and whether they meet.
fn edges(g: &mut Lcg, b: &Body) -> (Vec<EdgeId>, bool) {
    let all: Vec<EdgeId> = b.edges().collect();
    let first = all[(g.next_u64() % all.len() as u64) as usize];
    let ends = |e: EdgeId| {
        let x = b.edge(e).unwrap();
        [x.start, x.end]
    };
    let pick = |g: &mut Lcg, meet: bool| -> Option<EdgeId> {
        let list: Vec<EdgeId> = all
            .iter()
            .copied()
            .filter(|&e| e != first && ends(e).iter().any(|v| ends(first).contains(v)) == meet)
            .collect();
        (!list.is_empty()).then(|| list[(g.next_u64() % list.len() as u64) as usize])
    };
    match g.next_u64() % 4 {
        0 | 1 => (vec![first], false),
        2 => match pick(g, false) {
            Some(e) => (vec![first, e], false),
            None => (vec![first], false),
        },
        _ => match pick(g, true) {
            Some(e) => (vec![first, e], true),
            None => (vec![first], false),
        },
    }
}

/// What blending an edge may cut away at most: its square corner, the
/// size each way, along its length and a size past each end.
fn corner(b: &Body, e: EdgeId, size: f64) -> f64 {
    let x = b.edge(e).unwrap();
    let c = b.curve(x.curve).unwrap();
    let len = match c {
        Curve::Circle(k) => 2.0 * PI * k.radius(),
        _ => c.point(x.interval[0]).distance(c.point(x.interval[1])),
    };
    size * size * (len + 2.0 * size)
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build: CI runs it in release"
)]
fn blends_of_random_primitives() {
    let mut g = Lcg::new(0x626c_656e_6473);
    let (mut built, mut overflow, mut other) = (0, 0, 0);
    for case in 0..48 {
        let (b, small) = body(&mut g);
        let (picked, _) = edges(&mut g, &b);
        let size = g.next_f64(0.02, 0.8) * small;
        let kind = match g.next_u64() % 3 {
            0 => BlendKind::Fillet { radius: size },
            1 => BlendKind::Chamfer(Chamfer::Equal { distance: size }),
            _ => {
                let fin = b.edge_fins(picked[0]).next().unwrap();
                let face = b.loop_(b.fin(fin).unwrap().loop_).unwrap().face;
                BlendKind::Chamfer(Chamfer::Distances {
                    first: size,
                    second: size * g.next_f64(0.5, 1.0),
                    first_face: b.face(face).unwrap().name,
                })
            }
        };
        let blends: Vec<EdgeBlend> = picked
            .iter()
            .map(|&e| EdgeBlend {
                edge: b.edge(e).unwrap().name,
                kind,
            })
            .collect();
        // A second edge's chamfer names a face of the first: give it two
        // equal distances instead.
        let blends: Vec<EdgeBlend> = blends
            .into_iter()
            .enumerate()
            .map(|(i, x)| match (i, x.kind) {
                (1, BlendKind::Chamfer(Chamfer::Distances { first, .. })) => EdgeBlend {
                    kind: BlendKind::Chamfer(Chamfer::Equal { distance: first }),
                    ..x
                },
                _ => x,
            })
            .collect();
        let key = OpKey(0xb1e0 + case);
        match blend(key, &b, &blends) {
            Ok((r, _)) => {
                built += 1;
                assert_eq!(check(&r), [], "case {case}");
                // Faces never cross, and every pair is checked.
                assert_eq!(check_intersections(&r), [], "case {case}");
                let (before, after) = (volume(&b), volume(&r));
                let most: f64 = picked.iter().map(|&e| corner(&b, e, size)).sum();
                assert!(after < before, "case {case}: {before} {after}");
                assert!(
                    after > before - most - 1e-4,
                    "case {case}: {before} {after} {most}"
                );
                // One thread gives the same bits.
                let pool = rayon::ThreadPoolBuilder::new()
                    .num_threads(1)
                    .build()
                    .unwrap();
                let (one, _) = pool.install(|| blend(key, &b, &blends)).unwrap();
                assert_eq!(one.dump(), r.dump(), "case {case}");
            }
            Err(Error::InvalidBlend(
                BlendError::Overflow { .. } | BlendError::RadiusTooLarge { .. },
            )) => overflow += 1,
            Err(Error::InvalidBlend(e)) => {
                other += 1;
                eprintln!("case {case}: {e:?}");
            }
            Err(e) => panic!("case {case}: {e:?}"),
        }
    }
    eprintln!("built {built}, overflowed {overflow}, refused {other}");
    assert!(built >= 16, "only {built} built");
    assert!(overflow >= 1, "{overflow}");
    assert!(other <= 4, "{other} refused");
}

/// Ribs on plates (#1758): a 60 × 40 × 5 mm plate, a rib of random
/// length, width and height anywhere on it, a wall at a random gap past
/// its end half the time, and a 1 mm block near the end a third of the
/// time. A random fillet up to half the rib's height on its front root
/// edge: both ends are free, so both are capped. Without the block every
/// case builds, checks clean and adds the fillet's exact swept volume;
/// with it, a case builds the same or refuses `Overflow` where the block
/// stands on the carried-on cut. One thread gives the same bits.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build: CI runs it in release"
)]
fn capped_ends_of_ribs_on_plates() {
    use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
    use ryukei::name::Name;
    const MM: f64 = 1e-3;
    let mm_volume = |b: &Body| {
        let m = tessellate(b, &MeshParams::new(1e-6, 0.1)).unwrap();
        assert!(m.faults.is_empty(), "{:?}", m.faults);
        check_mesh(b, &m).unwrap();
        let v: f64 = m
            .welded_triangles()
            .map(|t| {
                let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
                a.dot(b.cross(c)) / 6.0
            })
            .sum();
        v / (MM * MM * MM)
    };
    let block = |key: u128, s: [f64; 3], at: [f64; 3]| {
        let b = primitive::block(
            OpKey(key),
            s[0] * MM,
            s[1] * MM,
            s[2] * MM,
            &Rigid::IDENTITY,
        )
        .unwrap()
        .0;
        (
            b,
            Rigid::translation(Vector3::new(at[0] * MM, at[1] * MM, at[2] * MM)),
        )
    };
    let at = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let mut g = Lcg::new(0x7269_6273);
    let (mut built, mut refused) = (0, 0);
    for case in 0..32u64 {
        let (x0, y0) = (g.next_f64(5.0, 20.0), g.next_f64(10.0, 25.0));
        let (len, w, h) = (
            g.next_f64(10.0, 25.0),
            g.next_f64(3.0, 8.0),
            g.next_f64(4.0, 12.0),
        );
        let r = g.next_f64(0.1, 0.5) * h;
        let mut tools = vec![block(2, [len, w, h], [x0, y0, 5.0])];
        if g.next_u64().is_multiple_of(2) {
            let gap = g.next_f64(0.5, 8.0);
            tools.push(block(3, [3.0, 40.0, 15.0], [x0 + len + gap, 0.0, 5.0]));
        }
        let boss = g.next_u64().is_multiple_of(3);
        if boss {
            let (x, y) = (
                x0 + len + g.next_f64(-2.0, 1.0),
                y0 - r + g.next_f64(-1.5, 1.0),
            );
            tools.push(block(4, [1.0, 1.0, 1.0], [x, y, 5.0]));
        }
        let plate = primitive::block(OpKey(1), 60.0 * MM, 40.0 * MM, 5.0 * MM, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let tools: Vec<Tool> = tools
            .iter()
            .enumerate()
            .map(|(i, (body, place))| Tool {
                key: ToolKey(i as u128 + 1),
                body,
                place: *place,
            })
            .collect();
        let b = boolean(OpKey(99), BooleanOp::Unite, &plate, &tools)
            .unwrap()
            .0;
        let root: Vec<Name> = b
            .edges()
            .filter(|&e| {
                let ed = b.edge(e).unwrap();
                let [p, q] =
                    [ed.start, ed.end].map(|v| b.vertex(v).unwrap().point.to_vector() / MM);
                at(p.y, y0)
                    && at(q.y, y0)
                    && at(p.z, 5.0)
                    && at(q.z, 5.0)
                    && [p.x, q.x]
                        .iter()
                        .all(|&x| x > x0 - 1e-6 && x < x0 + len + 1e-6)
            })
            .map(|e| b.edge(e).unwrap().name)
            .collect();
        assert_eq!(root.len(), 1, "case {case}");
        let blends = [EdgeBlend {
            edge: root[0],
            kind: BlendKind::Fillet { radius: r * MM },
        }];
        let key = OpKey(0xb0 + u128::from(case));
        match blend(key, &b, &blends) {
            Ok((o, _)) => {
                built += 1;
                assert_eq!(check(&o), [], "case {case}");
                assert_eq!(check_intersections(&o), [], "case {case}");
                let want = mm_volume(&b) + (1.0 - PI / 4.0) * r * r * len;
                let got = mm_volume(&o);
                let bound = 1e-3 * PI / 2.0 * r * len;
                assert!(
                    (got - want).abs() <= bound,
                    "case {case}: {got} against {want}"
                );
                let pool = rayon::ThreadPoolBuilder::new()
                    .num_threads(1)
                    .build()
                    .unwrap();
                let (one, _) = pool.install(|| blend(key, &b, &blends)).unwrap();
                assert_eq!(one.dump(), o.dump(), "case {case}");
            }
            Err(Error::InvalidBlend(BlendError::Overflow { edge, .. })) if boss => {
                assert_eq!(edge, root[0], "case {case}");
                refused += 1;
            }
            Err(e) => panic!("case {case}: {e:?}"),
        }
    }
    eprintln!("built {built}, refused {refused}");
    assert!(
        built >= 24 && refused >= 1,
        "{built} built, {refused} refused"
    );
}
