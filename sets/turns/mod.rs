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
            let line = format!("TB {op:?} {:x} {:x} edges {n}\n", hash(&went), hash(&format!("{x:?}")));
            std::fs::OpenOptions::new().create(true).append(true).open(file).unwrap().write_all(line.as_bytes()).unwrap();
        }
    }
    r
}
