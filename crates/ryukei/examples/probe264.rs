//! Probe for #264 (ryukei 30.A, design 1454): NIST CTC 02's AP242
//! cylinder (face 5) and cone (face 8), tangent at the one vertex V they
//! share. Walks circles round V on face A's surface, from 1 µm to 8 mm
//! out, finds every point where A's surface crosses B's (the sign of the
//! offset from B's surface along B's normal changing between neighbouring
//! samples, then bisected), and places each crossing against both faces
//! with `point_in_face`, with its distance to the nearest edge of either
//! face in that edge's tolerances. Ends with the worst crossing inside
//! both faces: none means the pair is clean.
//!
//! `cargo run --release -p ryukei --example probe264 -- \
//!    crates/ryukei/tests/data/nist_ctc_02_tangent_vertex.body [A B]`

use core::f64::consts::PI;
use ryukei::geom::{Point2, Point3, Surface};
use ryukei::intersect::{Place, point_in_face};
use ryukei::topo::{Body, EdgeId, FaceId, VertexId};

fn face(body: &Body, i: usize) -> FaceId {
    body.faces()
        .find(|f| format!("{f:?}") == format!("FaceId({i})"))
        .expect("no such face")
}

fn vertices(body: &Body, f: FaceId) -> Vec<VertexId> {
    let mut out = Vec::new();
    for l in body.face_loops(f) {
        for fin in body.loop_fins(l) {
            out.extend(body.fin_start(fin));
        }
    }
    out
}

fn edges(body: &Body, f: FaceId) -> Vec<EdgeId> {
    let mut out: Vec<EdgeId> = body
        .face_loops(f)
        .flat_map(|l| {
            body.loop_fins(l)
                .map(|fin| body.fin(fin).unwrap().edge)
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The offset of `p` from `s` along its normal at the foot: signed.
fn side(s: &Surface, p: Point3) -> f64 {
    let pr = s.project(p);
    let (u, v) = pr.param;
    match s.normal(u, v) {
        Some(n) => (p - pr.point).dot(n.get()),
        None => f64::NAN,
    }
}

/// The nearest edge of `fs` to `p`: the edge and its distance.
fn nearest(body: &Body, fs: &[FaceId], p: Point3) -> (EdgeId, f64) {
    let mut best = (None, f64::INFINITY);
    for &f in fs {
        for e in edges(body, f) {
            let x = body.edge(e).unwrap();
            let c = body.curve(x.curve).unwrap();
            let (t0, t1) = (x.interval[0], x.interval[1]);
            // Sampled then refined by projection, clamped to the edge.
            let mut d = f64::INFINITY;
            for k in 0..=64 {
                let t = t0 + (t1 - t0) * f64::from(k) / 64.0;
                d = d.min(c.point(t).distance(p));
            }
            let foot = c.project(p);
            if foot.param >= t0 && foot.param <= t1 {
                d = d.min(foot.distance);
            }
            if d < best.1 {
                best = (Some(e), d);
            }
        }
    }
    (best.0.unwrap(), best.1)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).expect("a .body file");
    let ia: usize = args.get(2).map_or(5, |s| s.parse().unwrap());
    let ib: usize = args.get(3).map_or(8, |s| s.parse().unwrap());
    let body = ryukei::codec::decode_body(&std::fs::read(path).unwrap()).unwrap();
    let (a, b) = (face(&body, ia), face(&body, ib));
    println!("faults {:?}", ryukei::check::check_intersections(&body));
    let va = vertices(&body, a);
    let shared: Vec<VertexId> = vertices(&body, b)
        .into_iter()
        .filter(|v| va.contains(v))
        .collect();
    println!("faces {a:?} and {b:?}, shared vertices {shared:?}");
    let sa = body.surface(body.face(a).unwrap().surface).unwrap();
    let sb = body.surface(body.face(b).unwrap().surface).unwrap();
    println!("A {sa:?}\nB {sb:?}");
    for e in edges(&body, a).into_iter().chain(edges(&body, b)) {
        println!(
            "edge {e:?} tolerance {:.3e}",
            body.edge(e).unwrap().tolerance.get()
        );
    }
    let mut worst = f64::INFINITY;
    for &v in &shared {
        let q = body.vertex(v).unwrap().point;
        println!(
            "vertex {v:?} at {q:?}, tolerance {:.3e}",
            body.vertex(v).unwrap().tolerance.get()
        );
        let (u0, v0) = sa.project(q).param;
        let ev = sa.eval(u0, v0);
        let (lu, lv) = (ev.du.length(), ev.dv.length());
        let n = 720;
        // Radii from 1 µm to 8 mm, a quarter of an octave apart.
        let mut s = 1e-6f64;
        while s <= 8e-3 {
            println!("s {s:.3e} m:");
            let at = |t: f64| {
                let (c, sn) = (ryukei::math::cos(t), ryukei::math::sin(t));
                (u0 + s * c / lu, v0 + s * sn / lv)
            };
            let g = |t: f64| {
                let (u, v) = at(t);
                side(sb, sa.point(u, v))
            };
            for k in 0..n {
                let (mut t0, mut t1) = (
                    2.0 * PI * f64::from(k) / f64::from(n),
                    2.0 * PI * f64::from(k + 1) / f64::from(n),
                );
                let (mut g0, g1) = (g(t0), g(t1));
                if (g0 * g1).partial_cmp(&0.0) != Some(core::cmp::Ordering::Less) {
                    continue;
                }
                for _ in 0..60 {
                    let tm = (t0 + t1) / 2.0;
                    let gm = g(tm);
                    if gm * g0 <= 0.0 {
                        t1 = tm;
                    } else {
                        t0 = tm;
                        g0 = gm;
                    }
                }
                let t = (t0 + t1) / 2.0;
                let (u, v) = at(t);
                let p = sa.point(u, v);
                let (ub, vb) = sb.project(p).param;
                let pa = point_in_face(&body, a, Point2::new(u, v));
                let pb = point_in_face(&body, b, Point2::new(ub, vb));
                let (e, d) = nearest(&body, &[a, b], p);
                let tol = body.edge(e).unwrap().tolerance.get();
                println!(
                    "   t {t:.4} A {pa:?} B {pb:?} nearest edge {e:?} at {d:.3e} m (= {:.2} tol)",
                    d / tol
                );
                if matches!(pa, Ok(Place::Inside)) && matches!(pb, Ok(Place::Inside)) {
                    worst = worst.min(d / tol);
                }
            }
            s *= ryukei::math::sqrt(core::f64::consts::SQRT_2);
        }
    }
    if worst.is_finite() {
        println!("worst crossing inside both faces: {worst:.2} tolerances from its nearest edge");
    } else {
        println!("no crossing inside both faces");
    }
}
