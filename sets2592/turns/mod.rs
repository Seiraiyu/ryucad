//! `boolean`, and every body it builds held to #2583's test: a spline edge
//! whose tangent turns back between neighbouring samples, 8 a knot span
//! (the test of `tests/slanted_bores.rs`). Each is a line of the file
//! `$TURNS`: the op, a hash of what went in (the same on every kernel), a
//! hash of what came out, the edges.
use core::f64::consts::PI;
use ryukei::boolean::{self, BooleanOp, Tool};
use ryukei::geom::{Curve, NurbsCurve, Vector3};
use ryukei::name::OpKey;
use ryukei::topo::Body;
use std::io::Write;

pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, x| {
        (h ^ x as u64).wrapping_mul(0x100000001b3)
    })
}

/// Spline edges that double back somewhere on their own interval.
pub fn turned(b: &Body) -> usize {
    splines(b)
        .filter(|(_, c, i)| turn(c, *i).runs_back())
        .count()
}

/// The spline edges, with their curves and their own intervals.
pub fn splines(
    b: &Body,
) -> impl Iterator<Item = (ryukei::topo::EdgeId, &NurbsCurve, [f64; 2])> + '_ {
    b.edges().filter_map(|e| {
        let g = b.edge(e).unwrap();
        match b.curve(g.curve) {
            Some(Curve::Nurbs(c)) => Some((e, &**c, g.interval)),
            _ => None,
        }
    })
}

/// How a spline turns over an interval, in radians: `tight`, the most within three neighbouring steps, 8 steps a span,
/// and `both`, the least of the two ways round where that is (0 where it only turns one way).
/// `coarse`: a step of a right angle or more on it (the test of `tests/slanted_bores.rs`, on this interval alone).
/// That alone is no fault: a hyperbola cut near a cone's tip bends that far within a step.
#[derive(Clone, Copy, Debug)]
pub struct Turn {
    pub tight: f64,
    pub both: f64,
    pub coarse: bool,
    pub at_end: bool,
    pub kink: bool,
}
impl Turn {
    /// Running back takes a turn round and another to go on. Two the same way (a loop) add up to more than half a turn
    /// in one place, which no plain bend does (one so sharp that it takes less than a tolerance's length, `kink`, is no
    /// bend either, wherever the other is: a cubic fitted to a curve that has none; only a conic, degree 2, may be); two opposite ways, or one with the edge ending there, turn both ways.
    pub fn runs_back(&self) -> bool {
        self.kink || self.tight > PI + 0.1 || self.tight > 2.0 && self.both > 0.05
    }
    /// A turn that sharp at the edge's own end, one way: the edge may start or end part way through a stretch run back,
    /// which its tangents alone can't tell from a bend. The faces' normals can. Never for a conic (degree 2).
    pub fn cannot_tell(&self) -> bool {
        !self.runs_back() && self.at_end
    }
}

/// The interval cut at the knots inside it, 8 steps a span; a periodic curve's knots again past its domain.
pub fn steps(c: &NurbsCurve, [from, to]: [f64; 2]) -> Vec<f64> {
    let k = c.knots().knots();
    let mut cut = vec![from];
    match c.period() {
        None => cut.extend(k.iter().copied()),
        Some(p) => {
            let (a, b) = (
                ((from - k[0]) / p).floor() as i64,
                ((to - k[0]) / p).floor() as i64,
            );
            for q in a..=b {
                cut.extend(k.iter().map(|u| u + q as f64 * p));
            }
        }
    }
    cut.retain(|t| *t >= from && *t < to);
    cut.push(to);
    cut.dedup_by(|b, a| *b - *a <= 1e-12 * (to - from));
    let mut at = vec![];
    for w in cut.windows(2) {
        at.extend((0..8).map(|i| w[0] + (w[1] - w[0]) * f64::from(i) / 8.0));
    }
    at.push(to);
    at
}

pub fn turn(c: &NurbsCurve, interval: [f64; 2]) -> Turn {
    let d = |t: f64| c.eval(t).d1;
    let at = steps(c, interval);
    let coarse = at.windows(2).any(|w| d(w[0]).dot(d(w[1])) <= 0.0);
    // Each step's turning, one way and the other: the way changes where a turn is against the last one that is more than rounding.
    let (mut way, mut last) = (0, None::<Vector3>);
    let each: Vec<[f64; 2]> = at
        .windows(2)
        .map(|w| {
            let (mut fine, mut sum) = (vec![], [0.0; 2]);
            follow(&d, w[0], w[1], 0, &mut fine);
            for (n, axis) in fine {
                if n > 1e-6 {
                    if last.is_some_and(|l| l.dot(axis) < 0.0) {
                        way = 1 - way;
                    }
                    last = Some(axis);
                }
                sum[way] += n;
            }
            sum
        })
        .collect();
    let (mut tight, mut both, mut at_end, mut kink) = (0.0f64, 0.0f64, false, false);
    for i in 0..each.len() {
        let w = &each[i..(i + 3).min(each.len())];
        let s = [0, 1].map(|k| w.iter().map(|x| x[k]).sum::<f64>());
        tight = tight.max(s[0] + s[1]);
        if c.degree() > 2 && s[0] + s[1] > 2.0 && !kink {
            kink = sharp(c, at[i], at[(i + 3).min(at.len() - 1)]);
        }
        at_end |= c.degree() > 2 && s[0] + s[1] > 2.0 && (i < 8 || i + 11 > each.len());
        // A little further round: what the edge does before and after the tight place.
        let v = &each[i.saturating_sub(8)..(i + 11).min(each.len())];
        let s2 = [0, 1].map(|k| v.iter().map(|x| x[k]).sum::<f64>());
        if s[0] + s[1] > 2.0 {
            both = both.max(s2[0].min(s2[1]));
        }
    }
    Turn {
        tight,
        both,
        coarse,
        at_end,
        kink,
    }
}

/// Whether the tangent swings by more than 2 radians within a length of the resolution, 1e-8 m, somewhere from `a` to
/// `b`: halved towards the half that turns more.
fn sharp(c: &NurbsCurve, mut a: f64, mut b: f64) -> bool {
    let d = |t: f64| c.eval(t).d1;
    let sum = |a: f64, b: f64| {
        let mut v = vec![];
        follow(&d, a, b, 0, &mut v);
        v.iter().map(|x| x.0).sum::<f64>()
    };
    for _ in 0..60 {
        let long: f64 = (0..16)
            .map(|i| [i, i + 1].map(|i| c.point(a + (b - a) * f64::from(i) / 16.0)))
            .map(|[p, q]| p.distance(q))
            .sum();
        if long < ryukei::tol::LINEAR_RESOLUTION {
            return sum(a, b) > 2.0;
        }
        // Three overlapping halves, so a turn at the middle isn't cut in two.
        let q = (b - a) / 4.0;
        let (_, lo) = [a, a + q, a + 2.0 * q]
            .map(|x| (sum(x, x + 2.0 * q), x))
            .into_iter()
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .unwrap();
        (a, b) = (lo, lo + 2.0 * q);
        if sum(a, b) <= 2.0 {
            return false;
        }
    }
    false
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

/// ryukei's own, its answer untouched. With `$WANT`, a file of input hashes (an empty one: all), only those are run, and each prints
/// its spline edges (`WC`), for `zz_run.rs` to judge apart from the booleans.
pub fn boolean(
    key: OpKey,
    op: BooleanOp,
    a: &Body,
    tools: &[Tool],
) -> Result<(Body, ryukei::name::Journal), ryukei::Error> {
    let went = || {
        hash(&tools.iter().fold(format!("{a:?}"), |s, t| {
            s + &format!("{:?}{:?}", t.body, t.place)
        }))
    };
    if let Some(want) = want() {
        let w = went();
        if !want.is_empty() && !want.contains(&w) {
            return boolean::boolean(key, op, a, &[]);
        }
        let r = boolean::boolean(key, op, a, tools);
        match &r {
            Ok((x, _)) => {
                let bits = |v: &mut dyn Iterator<Item = f64>| {
                    v.map(|x| format!("{:x}", x.to_bits()))
                        .collect::<Vec<_>>()
                        .join(",")
                };
                let out = hash(&format!("{x:?}"));
                let mut o = format!("\nWT {op:?} {w:x} {out:x} built\n");
                for (e, c, i) in splines(x) {
                    let k = c.knots();
                    o += &format!(
                        "WC {op:?} {w:x} {e:?} {} {} {} {} {} {} {}\n",
                        bits(&mut i.into_iter()),
                        k.degree(),
                        k.is_periodic(),
                        bits(&mut k.knots().iter().copied()),
                        k.mults()
                            .iter()
                            .map(|m| m.to_string())
                            .collect::<Vec<_>>()
                            .join(","),
                        bits(&mut c.control_points().flat_map(|p| [p.x, p.y, p.z])),
                        bits(&mut c.weights().iter().copied())
                    );
                }
                print!("{o}");
            }
            Err(e) => println!(
                "\nWT {op:?} {w:x} refused {}",
                format!("{e:?}").replace('\n', " ")
            ),
        }
        return r;
    }
    let r = boolean::boolean(key, op, a, tools);
    if let (Ok((x, _)), Ok(file)) = (&r, std::env::var("TURNS")) {
        let n = turned(x);
        if n > 0 {
            let line = format!(
                "TB {op:?} {:x} {:x} edges {n}\n",
                went(),
                hash(&format!("{x:?}"))
            );
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
                .unwrap()
                .write_all(line.as_bytes())
                .unwrap();
        }
    }
    r
}

fn want() -> Option<&'static std::collections::HashSet<u64>> {
    static W: std::sync::OnceLock<Option<std::collections::HashSet<u64>>> =
        std::sync::OnceLock::new();
    W.get_or_init(|| {
        Some(
            std::fs::read_to_string(std::env::var("WANT").ok()?)
                .unwrap()
                .split_whitespace()
                .map(|x| u64::from_str_radix(x, 16).unwrap())
                .collect(),
        )
    })
    .as_ref()
}
