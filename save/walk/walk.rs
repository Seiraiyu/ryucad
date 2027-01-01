// The walk check: a second judge of a point where `point_in_body` and the shapes' formulas disagree (#2416).
// Copy beside a judge in crates/ryukei/tests and `include!("walk.rs")`.
//
// Each formula must change by at most the distance moved (a true signed distance does, and so does a max or min of them;
// `x*x + y*y - r*r` does NOT). A step shorter than the least of them crosses no surface, so every point reached has the
// same true answer as the first. It assumes the body's faces lie on the shapes' surfaces.
//
// - `misread`: the point test gave two answers inside one such region, so it is wrong somewhere in it. Proved.
// - `cell`: the roomiest place reached. `Right`: all 60 points there agree with the formulas, so the first answer was a misread.
//   `Wrong`: none does, at either end: the body itself looks wrong there; take a mesh to it. `Unsure`: anything else.
// It judges the region it walks in and no other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell { Right, Wrong, Unsure }
#[derive(Clone, Copy, Debug)]
pub struct Walked { pub misread: bool, pub cell: Cell, pub here: [usize; 3], pub there: [usize; 3], pub at: [f64; 3], pub room: f64 }

/// `fs`: every shape's signed distance. `ask`: the body's answer, `None` where it has none. `want`: the formulas' answer at `p`.
pub fn walk(fs: &[&dyn Fn([f64; 3]) -> f64], ask: &dyn Fn([f64; 3]) -> Option<bool>, want: bool, p: [f64; 3]) -> Walked {
    let mut g = ryukei_testkit::Lcg::new(99);
    let mut n = move || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
    let room = |p: [f64; 3]| fs.iter().map(|f| f(p).abs()).fold(f64::INFINITY, f64::min);
    // A point within `r` of `c`.
    let mut near = |c: [f64; 3], r: f64| loop {
        let v = [n() * 2.0 - 1.0, n() * 2.0 - 1.0, n() * 2.0 - 1.0];
        if v[0] * v[0] + v[1] * v[1] + v[2] * v[2] <= 1.0 { return [c[0] + v[0] * r, c[1] + v[1] * r, c[2] + v[2] * r]; }
    };
    let (mut q, mut m) = (p, room(p));
    for _ in 0..600 {
        let (mut best, was) = ((q, m), m);
        for _ in 0..40 { let c = near(q, 0.9 * m); let r = room(c); if r > best.1 { best = (c, r); } }
        (q, m) = best;
        if m <= was * (1.0 + 1e-6) || m > 1e-4 { break; }
    }
    let mut tally = |c: [f64; 3], r: f64| {
        let mut t = [0usize; 3];
        for _ in 0..60 { match ask(near(c, r)) { Some(a) if a == want => t[0] += 1, Some(_) => t[1] += 1, None => t[2] += 1 } }
        t
    };
    let first = ask(p);
    let (here, there) = (tally(p, 0.9 * room(p)), tally(q, 0.9 * m));
    let good = here[0] + there[0] > 0 || first == Some(want);
    let bad = here[1] + there[1] > 0 || first == Some(!want);
    let cell = if there[0] == 60 { Cell::Right } else if there[1] == 60 && here[0] == 0 && first != Some(want) { Cell::Wrong } else { Cell::Unsure };
    Walked { misread: good && bad, cell, here, there, at: q, room: m }
}
