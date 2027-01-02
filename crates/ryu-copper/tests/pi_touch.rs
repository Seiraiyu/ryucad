//! PI's copper joins what it touches and nothing else (#2915): seeded
//! layouts of tracks, pads or pours (rectangles) and barrels, each pair
//! joined or not by exact gaps and a union-find, against the ways
//! [`Paths`] finds. Layouts with a gap within 10 nm of touching are left
//! out, and off the mesh's grid those with two rectangles nearer than
//! 0.15 mm, which a 0.1 mm mesh can't tell apart. Of the same layouts'
//! currents, without a mesh to compare with: a track or barrel every way
//! from the source to the load goes through, or two of them together,
//! carry all the load's, when all that feeds a track touches it before all
//! it feeds does and some of it between lies by itself (along its side, or
//! over other copper, each section carries a part; so does each span of a
//! barrel fed from both ends). Debug builds run a tenth
//! of the cases.

use rayon::prelude::*;
use ryu_board::geom::Point;
use ryu_board::model::Polarity;
use ryu_board::testing::Lcg;
use ryu_copper::pi::{Barrel, Paths, Problem, Sheet, Strip, Tap, solve};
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

    /// How far along it `o` touches it, first and last, out by 20 µm at the
    /// most.
    fn reach(&self, o: &Piece) -> (f64, f64) {
        const STEP: f64 = 20_000.0;
        let (mut from, mut out) = (0.0, (f64::INFINITY, f64::NEG_INFINITY));
        for w in self.line.windows(2) {
            let long = dist(w[0], w[1], w[1]);
            let steps = (long / STEP).ceil();
            for k in 0..=steps as usize {
                let t = k as f64 / steps.max(1.0);
                let at = (
                    w[0].0 + (w[1].0 - w[0].0) * t,
                    w[0].1 + (w[1].1 - w[0].1) * t,
                );
                let disc = Piece {
                    layers: self.layers.clone(),
                    line: vec![at, at],
                    rect: None,
                    ..*self
                };
                if disc.gap(o) <= STEP {
                    let s = from + long * t;
                    out = (out.0.min(s - STEP), out.1.max(s + STEP));
                }
            }
            from += long;
        }
        out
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

/// Seed `seed`'s layout of up to `most` pieces, its rectangles on the mesh's grid when `aligned`.
fn layout(seed: u64, aligned: bool, most: i64) -> Vec<Piece> {
    let mut g = Lcg::new(seed);
    let q = if aligned { 100_000 } else { 1 };
    (0..g.range(2, most))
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

/// Which pieces of `all` touch, a pair each; `None` when a gap is too near
/// touching to ask, or two rectangles share only a corner.
fn touching(all: &[Piece], aligned: bool) -> Option<Vec<(usize, usize)>> {
    let mut out = Vec::new();
    for i in 0..all.len() {
        for j in 0..i {
            let d = all[i].gap(&all[j]);
            let sheets = all[i].rect.is_some() && all[j].rect.is_some();
            if (d.abs() < 10.0 && !(sheets && aligned)) || (sheets && !aligned && d < 150_000.0) {
                return None;
            }
            if let (Some((a, b)), Some((c, e))) = (all[i].rect, all[j].rect) {
                // Two that share a corner and no more: no width to cross.
                let (w, h) = (b.0.min(e.0) - a.0.max(c.0), b.1.min(e.1) - a.1.max(c.1));
                if d <= 1.0 && w <= 0.0 && h <= 0.0 {
                    return None;
                }
            }
            if d <= 1.0 {
                out.push((i, j));
            }
        }
    }
    Some(out)
}

/// `n` things in their sets once each of `pairs` is joined.
fn joined(n: usize, pairs: impl Iterator<Item = (usize, usize)>) -> Vec<usize> {
    let mut of: Vec<usize> = (0..n).collect();
    for (i, j) in pairs {
        let (a, b) = (root(&of, i), root(&of, j));
        of[a] = b;
    }
    of
}

/// What the ways of seed `seed`'s layout say wrongly; `None` when a gap is
/// too near touching to ask.
fn wrong(seed: u64, aligned: bool) -> Option<Vec<String>> {
    let all = layout(seed, aligned, 8);
    let of = joined(all.len(), touching(&all, aligned)?.into_iter());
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

/// What the currents of seed `seed`'s layout say too low, 1 A from its
/// first piece to another it is joined to, and how many cuts were asked;
/// `None` when nothing can be asked.
fn short(seed: u64) -> Option<(usize, Vec<String>)> {
    let all = layout(seed, true, 20);
    let pairs = touching(&all, true)?;
    // A barrel is its land on each layer, apart from what it joins them
    // by: an atom for each piece, and a barrel's again for each layer.
    let mut atoms: Vec<(usize, Option<usize>)> = Vec::new();
    for (k, s) in all.iter().enumerate() {
        if s.barrel {
            atoms.extend(s.layers.iter().map(|l| (k, Some(*l))));
        } else {
            atoms.push((k, None));
        }
    }
    let on = |a: (usize, Option<usize>)| a.1.unwrap_or(all[a.0].layers[0]);
    let mut near: Vec<(usize, usize)> = Vec::new();
    for (x, a) in atoms.iter().enumerate() {
        for (y, b) in atoms[..x].iter().enumerate() {
            if on(*a) == on(*b) && pairs.contains(&(a.0.max(b.0), a.0.min(b.0))) {
                near.push((x, y));
            }
        }
    }
    // Whether the source reaches the load without the pieces of `cut`: a
    // track gone, a barrel's lands left.
    let (from, to) = {
        let ask: Vec<usize> = (0..all.len()).filter(|k| all[*k].tap().is_some()).collect();
        let of = joined(all.len(), pairs.iter().copied());
        let from = *ask.first()?;
        let far = |k: &&usize| **k != from && root(&of, **k) == root(&of, from);
        (from, *ask.iter().rev().find(far)?)
    };
    let sides = |cut: &[usize]| {
        let gone = |x: usize| atoms[x].1.is_none() && cut.contains(&atoms[x].0);
        let touch = near.iter().copied().filter(|&(x, y)| !gone(x) && !gone(y));
        let drilled = (1..atoms.len())
            .filter(|&x| atoms[x].0 == atoms[x - 1].0 && !cut.contains(&atoms[x].0))
            .map(|x| (x, x - 1));
        let of = joined(atoms.len(), touch.chain(drilled));
        let at = |k: usize| root(&of, atoms.iter().position(|a| a.0 == k).unwrap());
        let (a, b) = (at(from), at(to));
        // Copper on neither side that two of the cut touch: a way round
        // from one to the other, which each then carries twice.
        let round = |k: usize| -> Vec<usize> {
            (0..atoms.len())
                .filter(|&x| match atoms[x].1 {
                    Some(_) if atoms[x].0 == k => true,
                    _ => near
                        .iter()
                        .any(|&(y, z)| (x == y && atoms[z].0 == k) || (x == z && atoms[y].0 == k)),
                })
                .map(|x| root(&of, x))
                .filter(|r| *r != a && *r != b)
                .collect()
        };
        let twice = match cut {
            [k, o] => {
                let o = round(*o);
                round(*k).iter().any(|r| o.contains(r))
            }
            _ => false,
        };
        (a != b).then(|| -> (Vec<Option<bool>>, bool) {
            let side = (0..atoms.len())
                .map(|x| match root(&of, x) {
                    r if r == a => Some(true),
                    r if r == b => Some(false),
                    _ => None,
                })
                .collect();
            (side, twice)
        })
    };
    // Whether all of `side`'s first touches track `k` before or after all
    // of its second, with a place between where nothing else does.
    let apart = |k: usize, side: &[Option<bool>]| {
        if all[k].barrel {
            let mut of = [Vec::new(), Vec::new()];
            for (x, a) in atoms.iter().enumerate().filter(|a| a.1.0 == k) {
                if let Some(first) = side[x] {
                    of[usize::from(first)].push(on(*a));
                }
            }
            let [a, b] = of;
            return a.iter().max() < b.iter().min() || b.iter().max() < a.iter().min();
        }
        let x = atoms.iter().position(|a| a.0 == k).unwrap();
        let none = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut a, mut b) = (none, none);
        let mut beside = Vec::new();
        for &(y, z) in near.iter().filter(|n| n.0 == x || n.1 == x) {
            let y = if y == x { z } else { y };
            let r = all[k].reach(&all[atoms[y].0]);
            let Some(first) = side[y] else {
                beside.push(r);
                continue;
            };
            let to = if first { &mut a } else { &mut b };
            *to = (to.0.min(r.0), to.1.max(r.1));
        }
        let (mut from, to) = if a.1 < b.0 { (a.1, b.0) } else { (b.1, a.0) };
        beside.sort_by(|x, y| x.0.total_cmp(&y.0));
        for r in &beside {
            if r.0 > from {
                break;
            }
            from = from.max(r.1);
        }
        from < to
    };
    let mut p = problem(&all, 500_000);
    p.sources.push((all[from].tap()?, 1.0));
    p.loads.push((all[to].tap()?, 1.0));
    let s = solve(&p).unwrap();
    let (mut strips, mut barrels) = (s.strips.iter(), s.barrels.iter());
    let amps: Vec<Option<f64>> = all
        .iter()
        .map(|x| match (x.rect, x.barrel) {
            (Some(_), _) => None,
            (None, true) => barrels.next().copied(),
            (None, false) => strips.next().copied(),
        })
        .collect();
    let ask: Vec<usize> = (0..all.len())
        .filter(|&k| k != from && k != to && amps[k].is_some())
        .collect();
    let (mut asked, mut out) = (0, Vec::new());
    let mut cut = |cut: &[usize]| {
        let Some((side, twice)) = sides(cut) else {
            return false;
        };
        if twice || !cut.iter().all(|k| apart(*k, &side)) {
            return true;
        }
        asked += 1;
        let sum: f64 = cut.iter().filter_map(|k| amps[*k]).sum();
        if sum < 1.0 - 1e-6 {
            out.push(format!(
                "seed {seed}, {from} to {to}, through {cut:?}: {sum} A"
            ));
        }
        true
    };
    let alone: Vec<usize> = ask.iter().copied().filter(|&k| cut(&[k])).collect();
    for (i, a) in ask.iter().enumerate() {
        for b in &ask[..i] {
            let touch = pairs.contains(&(*a.max(b), *a.min(b)));
            if !touch && !alone.contains(a) && !alone.contains(b) {
                cut(&[*a, *b]);
            }
        }
    }
    Some((asked, out))
}

#[test]
fn what_every_way_goes_through_carries_it_all() {
    let all: Vec<(usize, Vec<String>)> = (0..2 * CASES).into_par_iter().filter_map(short).collect();
    let asked: usize = all.iter().map(|x| x.0).sum();
    assert!(asked as u64 > CASES / 4, "{asked}");
    let low: Vec<&String> = all.iter().flat_map(|x| &x.1).collect();
    assert!(
        low.is_empty(),
        "{} of {asked} low, {:#?}",
        low.len(),
        &low[..low.len().min(12)]
    );
}

/// What of seed `seed`'s layout changes when its tracks and barrels are
/// given in another order and the tracks the other way along; `None` when
/// nothing can be asked.
fn changed(seed: u64) -> Option<Vec<String>> {
    let all = layout(seed, true, 14);
    let pairs = touching(&all, true)?;
    let of = joined(all.len(), pairs.iter().copied());
    let asked: Vec<usize> = (0..all.len()).filter(|k| all[*k].tap().is_some()).collect();
    let from = *asked.first()?;
    let far = |k: &&usize| **k != from && root(&of, **k) == root(&of, from);
    let to = *asked.iter().rev().find(far)?;
    let read = |order: &[usize], back: bool| {
        let given: Vec<Piece> = order
            .iter()
            .map(|&k| {
                let mut line = all[k].line.clone();
                if back && all[k].rect.is_none() {
                    line.reverse();
                }
                Piece {
                    layers: all[k].layers.clone(),
                    line,
                    ..all[k]
                }
            })
            .collect();
        let mut p = problem(&given, 500_000);
        let spans: Vec<Vec<f64>> = p.barrels.iter().map(|b| vec![1e5; b.g.len()]).collect();
        let (a, b) = (all[from].tap().unwrap(), all[to].tap().unwrap());
        let way = Paths::new(&p, &spans).unwrap().distance(a, &[b]).unwrap();
        p.sources.push((a, 1.0));
        p.loads.push((b, 1.0));
        let s = solve(&p).unwrap();
        let (mut strips, mut barrels) = (s.strips.iter(), s.barrels.iter());
        let mut amps = vec![0.0; all.len()];
        for &k in order.iter().filter(|k| all[**k].rect.is_none()) {
            let of = if all[k].barrel {
                &mut barrels
            } else {
                &mut strips
            };
            amps[k] = *of.next().unwrap();
        }
        (way, amps)
    };
    let mut order: Vec<usize> = (0..all.len()).collect();
    let (way, amps) = read(&order, false);
    let mut g = Lcg::new(seed ^ 0x5eed);
    for k in (1..order.len()).rev() {
        order.swap(k, g.range(0, k as i64) as usize);
    }
    let (there, back) = read(&order, true);
    let mut out = Vec::new();
    if (way - there).abs() > 1.0 {
        out.push(format!(
            "seed {seed}, {from} to {to}: {way} nm, then {there} nm"
        ));
    }
    for (k, (a, b)) in amps.iter().zip(&back).enumerate() {
        if (a - b).abs() > 1e-6 {
            out.push(format!(
                "seed {seed}, {from} to {to}, {k}: {a} A, then {b} A"
            ));
        }
    }
    Some(out)
}

#[test]
fn the_order_it_is_given_in_changes_nothing() {
    let all: Vec<Vec<String>> = (0..CASES).into_par_iter().filter_map(changed).collect();
    assert!(all.len() as u64 > CASES / 4, "{}", all.len());
    let wrong: Vec<&String> = all.iter().flatten().collect();
    assert!(
        wrong.is_empty(),
        "{} of {} changed, {:#?}",
        wrong.len(),
        all.len(),
        &wrong[..wrong.len().min(12)]
    );
}
