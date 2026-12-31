//! `boolean`, and every body it builds held to #2583's test: a spline edge
//! whose tangent turns back between neighbouring samples, 8 a knot span
//! (the test of `tests/slanted_bores.rs`). Each is a line of the file
//! `$TURNS`: the op, a hash of what went in (the same on every kernel), a
//! hash of what came out, the edges.
use ryukei::boolean::{self, BooleanOp, Tool};
use ryukei::geom::{Curve, Vector3};
use ryukei::name::OpKey;
use ryukei::topo::Body;
use std::io::Write;

pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3))
}

pub fn turned(b: &Body) -> usize {
    b.edges()
        .filter(|e| {
            let Some(Curve::Nurbs(c)) = b.curve(b.edge(*e).unwrap().curve) else { return false };
            let (knots, mut last) = (c.knots().flat(), None::<Vector3>);
            for w in knots.windows(2).filter(|w| w[1] > w[0]) {
                for k in 0..8 {
                    let d = c.eval(w[0] + (w[1] - w[0]) * f64::from(k) / 8.0).d1;
                    if last.is_some_and(|l| l.dot(d) <= 0.0) { return true; }
                    last = Some(d);
                }
            }
            false
        })
        .count()
}

/// ryukei's own, its answer untouched.
pub fn boolean(key: OpKey, op: BooleanOp, a: &Body, tools: &[Tool]) -> Result<(Body, ryukei::name::Journal), ryukei::Error> {
    let r = boolean::boolean(key, op, a, tools);
    if let (Ok((x, _)), Ok(file)) = (&r, std::env::var("TURNS")) {
        let n = turned(x);
        if n > 0 {
            let went = tools.iter().fold(format!("{a:?}"), |s, t| s + &format!("{:?}{:?}", t.body, t.place));
            let line = format!("TB {op:?} {:x} {:x} edges {n} {:?}\n", hash(&went), hash(&format!("{x:?}")), measured(x));
            std::fs::OpenOptions::new().create(true).append(true).open(file).unwrap().write_all(line.as_bytes()).unwrap();
        }
    }
    r
}

/// Whether a spline curve runs back along itself between `lo` and `hi`,
/// and the longest stretch it does so: its tangent against the cross
/// product of the two surfaces' normals, 400 steps a span. Past the end of
/// a periodic curve the knots go on.
pub fn back_over(c: &ryukei::geom::NurbsCurve, s: &[ryukei::geom::Surface], lo: f64, hi: f64) -> (bool, f64) {
    let mut at = vec![lo, hi];
    for k in c.knots().flat() { for turn in -2..=2 { let k = k + f64::from(turn) * c.period().unwrap_or(0.0); if k > lo && k < hi { at.push(k); } } }
    at.sort_by(f64::total_cmp); at.dedup();
    let (mut way, mut most, mut len, mut side, mut last) = ([0.0f64; 2], [0.0f64; 2], 0.0f64, None::<usize>, None::<ryukei::geom::Point3>);
    let mut seen = [false; 2];
    for w in at.windows(2) { for m in 0..=400 {
        let x = c.eval(w[0] + (w[1] - w[0]) * f64::from(m) / 400.0);
        let step = last.map_or(0.0, |l| l.distance(x.point)); last = Some(x.point);
        let n: Vec<_> = s.iter().filter_map(|s| { let (u, v) = s.project(x.point).param; s.normal(u, v) }).collect();
        if n.len() != 2 || x.d1.length() == 0.0 { continue }
        let cos = Vector3::from(n[0]).cross(Vector3::from(n[1])).dot(x.d1) / x.d1.length();
        if cos.abs() < 1e-6 { continue }
        let d = usize::from(cos < 0.0); seen[d] = true;
        if side == Some(d) { len += step } else { len = step; side = Some(d) }
        way[d] += step; most[d] = most[d].max(len);
    } }
    (seen[0] && seen[1], most[usize::from(way[1] < way[0])])
}
/// Spline edges: flagged by the sampled test, running back somewhere on
/// their whole curve, running back on the stretch the edge uses; and the
/// longest such stretch.
pub fn measured(b: &Body) -> (usize, usize, usize, f64) {
    let (mut whole, mut used, mut worst) = (0, 0, 0.0f64);
    for e in b.edges() {
        let ed = b.edge(e).unwrap();
        let Some(Curve::Nurbs(c)) = b.curve(ed.curve) else { continue };
        let s: Vec<_> = b.edge_fins(e).map(|f| b.surface(b.face(b.loop_(b.fin(f).unwrap().loop_).unwrap().face).unwrap().surface).unwrap().clone()).collect();
        if s.len() != 2 { continue }
        let d = c.domain();
        whole += usize::from(back_over(c, &s, d[0], d[1]).0);
        let (back, len) = back_over(c, &s, ed.interval[0], ed.interval[1]);
        if back { used += 1; worst = worst.max(len); }
    }
    (turned(b), whole, used, worst)
}
