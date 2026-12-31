//! Scratch, never committed to the PR: seeded cuts, every face pair measured.
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Point3, Rigid, Vector3};
use ryukei::measure::{Entity, ExtentOptions, extent};
use ryukei::mesh::{BodyMesh, MeshParams, tessellate};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::{Body, FaceId};
use ryukei_testkit::Lcg;
use std::time::Instant;

fn points(b: &Body, m: &BodyMesh, f: FaceId) -> Vec<Point3> {
    let fm = m.faces.iter().find(|x| x.face == f).unwrap();
    let s = b.surface(b.face(f).unwrap().surface).unwrap();
    let mut out = vec![];
    for t in &m.triangles[fm.triangles.start as usize..fm.triangles.end as usize] {
        let [p, q, w] = t.map(|c| m.corners[c as usize].uv);
        let inner = std::env::var("CORNERS").is_err();
        for (i, j) in [(0., 0.), (1., 0.), (0., 1.), (0.33, 0.33), (0.5, 0.5)]
            .into_iter()
            .take(if inner { 5 } else { 3 })
        {
            let uv = p + (q - p) * i + (w - p) * j;
            out.push(s.point(uv.x, uv.y));
        }
    }
    let k = out.len().div_ceil(6000);
    out.into_iter().step_by(k).collect()
}

#[test]
fn survey() {
    let get = |k: &str, d: u64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let (from, n) = (get("FROM", 0), get("COUNT", 60));
    let (mut lost, mut pairs) = (0, 0);
    for seed in from..from + n {
        let mut g = Lcg::new(seed * 7919 + 13);
        let r = 10f64.powf(g.next_f64(-1.5, 2.0));
        let l = 10f64.powf(g.next_f64(-2.0, -0.7));
        let kind = seed % 4;
        let id = Rigid::IDENTITY;
        let up = Rigid::translation(Vector3::new(0.0, 0.0, -2.0 * l));
        let (c, top) = match kind {
            0 => (primitive::cylinder(OpKey(1), r, 4.0 * l, &up), r),
            1 => (
                primitive::cone(
                    OpKey(1),
                    2.0 * r,
                    2.0 * r,
                    &Rigid::translation(Vector3::new(0.0, 0.0, -r)),
                ),
                r,
            ),
            2 => (primitive::sphere(OpKey(1), r, &id), r),
            _ => (primitive::torus(OpKey(1), r, r / 3.0, &id), 4.0 / 3.0 * r),
        };
        let Ok((c, _)) = c else {
            println!("{seed} noprim");
            continue;
        };
        let (h, z) = (l * g.next_f64(0.2, 1.0), l * g.next_f64(0.3, 1.5));
        let at = Vector3::new(
            top - h * g.next_f64(0.3, 0.8),
            -l * g.next_f64(0.2, 0.8),
            -z * g.next_f64(0.2, 0.8),
        );
        let Ok((b, _)) = primitive::block(OpKey(4), h, l, z, &Rigid::translation(at)) else {
            continue;
        };
        let tool = [Tool {
            body: &c,
            place: id,
            key: ToolKey(1),
        }];
        let Ok((b, _)) = boolean(OpKey(9), BooleanOp::Intersect, &b, &tool) else {
            println!("{seed} nobool");
            continue;
        };
        // A bore across it, so that rims have no closed form.
        let turn = Rigid::rotation(
            Vector3::new(
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
                g.next_f64(-1.0, 1.0),
            )
            .normalize()
            .unwrap(),
            g.next_f64(0.0, 3.0),
        );
        let to = Rigid::translation(Vector3::new(top - 0.1 * h, 0.0, 0.0));
        let (rod, _) = primitive::cylinder(
            OpKey(5),
            0.12 * l,
            6.0 * l,
            &Rigid::translation(Vector3::new(0.0, 0.0, -3.0 * l)),
        )
        .unwrap();
        let tool = [Tool {
            body: &rod,
            place: to.then_after(&turn),
            key: ToolKey(1),
        }];
        let Ok((b, _)) = boolean(OpKey(10), BooleanOp::Subtract, &b, &tool) else {
            println!("{seed} nobore");
            continue;
        };
        let size = l;
        let chord: f64 = std::env::var("CHORD")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1e-4);
        println!("SEED {seed} kind {kind} r {r} l {l}");
        let Ok(m) = tessellate(&b, &MeshParams::new(size * chord, 0.3)) else {
            println!("{seed} nomesh");
            continue;
        };
        let faces: Vec<_> = b.faces().collect();
        let pts: Vec<_> = faces.iter().map(|&f| points(&b, &m, f)).collect();
        let all: Vec<Point3> = pts.iter().flatten().copied().collect();
        for (i, (e, pts)) in faces
            .iter()
            .map(|&f| Entity::Face(f))
            .chain([Entity::Body])
            .zip(pts.iter().chain([&all]))
            .enumerate()
        {
            for k in 0..3 {
                let d = Vector3::new(
                    g.next_f64(-1.0, 1.0),
                    g.next_f64(-1.0, 1.0),
                    g.next_f64(-1.0, 1.0),
                )
                .normalize()
                .unwrap();
                let (mut lo, mut hi) = (f64::MAX, f64::MIN);
                for p in pts {
                    let v = p.to_vector().dot(d.get());
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
                let t = Instant::now();
                let r = extent((&b, e, &id), d, &ExtentOptions::default());
                let ms = t.elapsed().as_secs_f64() * 1e3;
                pairs += 1;
                match r {
                    Ok(r) => {
                        for (name, v, s, sign) in [("lo", r.min, lo, -1.0), ("hi", r.max, hi, 1.0)]
                        {
                            let (v, e) = (v.value(), v.bound());
                            if sign * s > sign * v + e + 1e-7 {
                                lost += 1;
                                println!("LOST {seed} {i} {k} {name} {v:e} {e:e} {s:e}");
                            }
                            println!("R {seed}.{i}.{k}.{name} {v:e} {e:e} {ms:.2}");
                        }
                    }
                    Err(x) => println!(
                        "R {seed}.{i}.{k} err {} {ms:.2}",
                        format!("{x:?}").replace(' ', "_")
                    ),
                }
            }
        }
    }
    println!("PAIRS {pairs} LOST {lost}");
}
