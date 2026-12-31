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

/// Spline edges that double back. 8 samples a span find a step of a right angle or more, but that alone is no fault: a
/// hyperbola cut near a cone's tip bends that far within a step. So such an edge is followed from end to end in steps of
/// under 3 degrees: a conic turns one way all along, while an edge that runs back also turns the other way (one that runs
/// past its end and back along itself: 180 degrees). (That the steps get small proves nothing: a doubled edge's tangent
/// turns smoothly too, only faster.) It is the edge's own part of the curve that is followed, not the whole curve.
pub fn turned(b: &Body) -> usize {
    b.edges()
        .filter(|e| {
            let g = b.edge(*e).unwrap();
            let Some(Curve::Nurbs(c)) = b.curve(g.curve) else { return false };
            let d = |t: f64| c.eval(t).d1;
            let mut at = vec![];
            for w in c.knots().flat().windows(2).filter(|w| w[1] > w[0]) {
                at.extend((0..8).map(|k| w[0] + (w[1] - w[0]) * f64::from(k) / 8.0));
            }
            if (1..at.len()).all(|i| d(at[i - 1]).dot(d(at[i])) > 0.0) { return false; }
            at.retain(|t| *t > g.interval[0] && *t < g.interval[1]);
            at.insert(0, g.interval[0]);
            at.push(g.interval[1]);
            let mut steps = vec![];
            for w in at.windows(2) { follow(&d, w[0], w[1], 0, &mut steps); }
            // Each step's way round, against the last that turned by more than rounding.
            let (mut way, mut last, mut turn) = (0, None::<Vector3>, [0.0f64; 2]);
            for (n, axis) in steps {
                if n > 1e-6 {
                    if last.is_some_and(|l| l.dot(axis) < 0.0) { way = 1 - way; }
                    last = Some(axis);
                }
                turn[way] += n;
            }
            if std::env::var("SAY").is_ok() { println!("  {e:?} turns {:.1} degrees one way, {:.1} the other", turn[0].to_degrees(), turn[1].to_degrees()); }
            turn[0].min(turn[1]) > 0.2
        })
        .count()
}

/// The turning from `a` to `b`, step by step: how far, and about which axis.
fn follow(d: &impl Fn(f64) -> Vector3, a: f64, b: f64, deep: u32, steps: &mut Vec<(f64, Vector3)>) {
    let m = a + (b - a) / 2.0;
    let (u, v, w) = (d(a), d(b), d(m));
    let angle = |u: Vector3, v: Vector3| u.cross(v).length().atan2(u.dot(v));
    if deep >= 5 && angle(u, w).max(angle(w, v)) < 0.05 || deep >= 48 {
        steps.push((angle(u, v), u.cross(v)));
        return;
    }
    follow(d, a, m, deep + 1, steps);
    follow(d, m, b, deep + 1, steps);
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
