//! PI's copper joins what it touches and nothing else (#2915): seeded
//! layouts of tracks, pads or pours (rectangles) and barrels, each pair
//! joined or not by exact gaps and a union-find, against the ways
//! [`Paths`] finds. Layouts with a gap within 10 nm of touching are left
//! out, and off the mesh's grid those with two rectangles nearer than
//! 0.15 mm, which a 0.1 mm mesh can't tell apart. Debug builds run a tenth
//! of the cases.

use rayon::prelude::*;
use ryu_board::geom::Point;
use ryu_board::model::Polarity;
use ryu_board::testing::Lcg;
use ryu_copper::pi::{Barrel, Paths, Problem, Sheet, Strip, Tap};
use ryu_copper::poly::{Rings, merge_layer};

const CASES: u64 = if cfg!(debug_assertions) {
    1_500
} else {
    15_000
};
const G: f64 = 2000.0;

type P = (f64, f64);

/// A piece of copper: a line of points, half as wide each side, filled when
/// it is a rectangle, on its layers.
struct Piece {
    layers: Vec<usize>,
    line: Vec<P>,
    width: f64,
    /// A rectangle's corners: its least and its most.
    rect: Option<(P, P)>,
    barrel: bool,
}

fn dist(p: P, a: P, b: P) -> f64 {
    let d = (b.0 - a.0, b.1 - a.1);
    let l2 = d.0 * d.0 + d.1 * d.1;
    let t = if l2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / l2).clamp(0.0, 1.0)
    };
    let (x, y) = (p.0 - a.0 - t * d.0, p.1 - a.1 - t * d.1);
    ryu_math::sqrt(x * x + y * y)
}

fn apart(a: P, b: P, c: P, d: P) -> f64 {
    let side = |a: P, b: P, p: P| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    if side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0 {
        return 0.0;
    }
    let all = [dist(a, c, d), dist(b, c, d), dist(c, a, b), dist(d, a, b)];
    all.into_iter().fold(f64::INFINITY, f64::min)
}

impl Piece {
    fn rect(layer: usize, a: P, b: P) -> Piece {
        Piece {
            layers: vec![layer],
            line: vec![a, (b.0, a.1), b, (a.0, b.1), a],
            width: 0.0,
            rect: Some((a, b)),
            barrel: false,
        }
    }

    fn holds(&self, p: P) -> bool {
        self.rect
            .is_some_and(|(a, b)| p.0 >= a.0 && p.0 <= b.0 && p.1 >= a.1 && p.1 <= b.1)
    }

    /// How far its copper is from `o`'s; negative when over it.
    fn gap(&self, o: &Piece) -> f64 {
        if !self.layers.iter().any(|l| o.layers.contains(l)) {
            return f64::INFINITY;
        }
        if self.holds(o.line[0]) || o.holds(self.line[0]) {
            return -1e6;
        }
        let mut least = f64::INFINITY;
        for a in self.line.windows(2) {
            for b in o.line.windows(2) {
                least = least.min(apart(a[0], a[1], b[0], b[1]));
            }
        }
        least - (self.width + o.width) / 2.0
    }

    /// Where its copper is asked after; a barrel's isn't.
    fn tap(&self) -> Option<Tap> {
        let at = match self.rect {
            Some((a, b)) => ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0),
            None => self.line[0],
        };
        (!self.barrel).then(|| Tap {
            at: point(at),
            layer: self.layers[0],
        })
    }
}

fn point(p: P) -> Point {
    Point::new(p.0 as i64, p.1 as i64)
}

fn root(of: &[usize], mut i: usize) -> usize {
    while of[i] != i {
        i = of[i];
    }
    i
}

/// Seed `seed`'s layout, its rectangles on the mesh's grid when `aligned`.
fn layout(seed: u64, aligned: bool) -> Vec<Piece> {
    let mut g = Lcg::new(seed);
    let q = if aligned { 100_000 } else { 1 };
    (0..g.range(2, 8))
        .map(|_| {
            let layer = g.range(0, 2) as usize;
            let place = |g: &mut Lcg| (g.range(0, 5_000_000), g.range(0, 5_000_000));
            let f = |p: (i64, i64)| (p.0 as f64, p.1 as f64);
            match g.range(0, 10) {
                0..3 => {
                    let (x, y) = place(&mut g);
                    let (w, h) = (g.range(300_000, 2_000_000), g.range(300_000, 2_000_000));
                    let (x, y, w, h) = (x / q * q, y / q * q, w / q * q, h / q * q);
                    Piece::rect(layer, f((x, y)), f((x + w, y + h)))
                }
                3..7 => Piece {
                    layers: vec![layer],
                    line: (0..g.range(2, 4)).map(|_| f(place(&mut g))).collect(),
                    width: (g.range(50_000, 400_000) * 2) as f64,
                    rect: None,
                    barrel: false,
                },
                _ => {
                    let from = g.range(0, 2) as usize;
                    let at = f(place(&mut g));
                    Piece {
                        layers: (from..=g.range(from as i64 + 1, 3) as usize).collect(),
                        line: vec![at, at],
                        width: (g.range(150_000, 500_000) * 2) as f64,
                        rect: None,
                        barrel: true,
                    }
                }
            }
        })
        .collect()
}

/// The layout as a problem whose taps may reach `reach`.
fn problem(all: &[Piece], reach: i64) -> Problem {
    let mut p = Problem {
        sheets: Vec::new(),
        strips: Vec::new(),
        barrels: Vec::new(),
        sources: Vec::new(),
        loads: Vec::new(),
        cell_nm: 100_000,
        reach_nm: reach,
        max_nodes: 1_000_000,
    };
    for layer in 0..3 {
        let parts: Vec<_> = all
            .iter()
            .filter(|s| s.rect.is_some() && s.layers[0] == layer)
            .map(|s| Rings {
                rings: vec![s.line[..4].iter().map(|q| point(*q)).collect()],
                bound: 0,
            })
            .map(|r| (Polarity::Positive, r))
            .collect();
        if !parts.is_empty() {
            p.sheets.push(Sheet {
                layer,
                copper: merge_layer(&parts, &[]),
                g_square: G,
                origin: None,
            });
        }
    }
    for s in all.iter().filter(|s| s.rect.is_none()) {
        if s.barrel {
            p.barrels.push(Barrel {
                at: point(s.line[0]),
                land_nm: s.width as i64,
                layers: s.layers.clone(),
                g: vec![1000.0; s.layers.len() - 1],
            });
        } else {
            p.strips.push(Strip {
                layer: s.layers[0],
                path: s.line.iter().map(|q| point(*q)).collect(),
                width_nm: s.width as i64,
                g_square: G,
            });
        }
    }
    p
}

/// What the ways of seed `seed`'s layout say wrongly; `None` when a gap is
/// too near touching to ask.
fn wrong(seed: u64, aligned: bool) -> Option<Vec<String>> {
    let all = layout(seed, aligned);
    let mut of: Vec<usize> = (0..all.len()).collect();
    for i in 0..all.len() {
        for j in 0..i {
            let d = all[i].gap(&all[j]);
            let sheets = all[i].rect.is_some() && all[j].rect.is_some();
            if (d.abs() < 10.0 && !(sheets && aligned)) || (sheets && !aligned && d < 150_000.0) {
                return None;
            }
            if d <= 1.0 {
                let (a, b) = (root(&of, i), root(&of, j));
                of[a] = b;
            }
        }
    }
    let p = problem(&all, 500_000);
    let spans: Vec<Vec<f64>> = p.barrels.iter().map(|b| vec![1e5; b.g.len()]).collect();
    let paths = Paths::new(&p, &spans).unwrap();
    let mut out = Vec::new();
    for i in 0..all.len() {
        for j in 0..i {
            let (Some(a), Some(b)) = (all[i].tap(), all[j].tap()) else {
                continue;
            };
            let joined = root(&of, i) == root(&of, j);
            let way = paths.distance(a, &[b]);
            if joined != way.is_some() {
                out.push(format!("seed {seed}, {i} to {j}: joined {joined}, {way:?}"));
            }
            let (x, y) = ((a.at.x - b.at.x) as f64, (a.at.y - b.at.y) as f64);
            let straight = ryu_math::sqrt(x * x + y * y);
            if way.is_some_and(|d| d + 300_000.0 < straight * 0.99) {
                out.push(format!("seed {seed}, {i} to {j}: {way:?} under {straight}"));
            }
        }
    }
    Some(out)
}

#[test]
fn copper_joins_what_it_touches_and_nothing_else() {
    for aligned in [true, false] {
        let asked: Vec<Vec<String>> = (0..CASES)
            .into_par_iter()
            .filter_map(|s| wrong(s, aligned))
            .collect();
        assert!(asked.len() as u64 > CASES / 2, "{}", asked.len());
        let wrong: Vec<&String> = asked.iter().flatten().collect();
        assert!(
            wrong.is_empty(),
            "{} wrong, {:#?}",
            wrong.len(),
            &wrong[..wrong.len().min(5)]
        );
    }
}
