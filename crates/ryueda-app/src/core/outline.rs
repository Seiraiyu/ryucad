//! A layer's fans with fewer points, for a very large board seen small
//! (#2951). The scene's shapes are flattened within a micrometre, and a
//! pixel of a whole board is hundreds: the scale board's 14.6 million
//! vertices a frame took a built-in graphics card 16 ms, most of them
//! inside one pixel. Drawing only: picking, renders and every check read
//! the board itself.

use crate::core::board::Fans;
use std::ops::Range;

/// How far a dropped point may be from the outline kept, in millimetres.
pub const WITHIN: f32 = 0.004;
/// The most of a pixel that may be.
pub const PIXEL: f64 = 1.0 / 8.0;
/// The fewest vertices a layer has before it is worth a second copy.
pub const LARGE: usize = 300_000;

/// Whether outlines within [`WITHIN`] look the same at `pixels` a
/// millimetre.
pub fn enough(pixels: f64) -> bool {
    f64::from(WITHIN) * pixels <= PIXEL
}

/// A layer's fans, each ring's points thinned.
pub struct Coarse {
    pub vertices: Vec<[f32; 2]>,
    /// Where each owner starts in the whole fans and here, in order, and
    /// both ends last.
    starts: Vec<(usize, usize)>,
}

impl Coarse {
    /// `f` with its rings thinned within [`WITHIN`], its owners shared
    /// between threads; `None` for a layer under [`LARGE`].
    pub fn of(f: &Fans) -> Option<Coarse> {
        (f.len() >= LARGE).then(|| Coarse::within(f, WITHIN))
    }

    fn within(f: &Fans, within: f32) -> Coarse {
        let mut owners: Vec<Range<usize>> = f.owners.values().cloned().collect();
        owners.sort_by_key(|r| r.start);
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        // Shared out by vertices: one plane may be half a layer.
        let each = f.len() / (threads * 4) + 1;
        let mut shares: Vec<&[Range<usize>]> = Vec::new();
        let mut rest = &owners[..];
        while let Some(first) = rest.first() {
            let n = rest.partition_point(|r| r.start < first.start + each);
            let (share, after) = rest.split_at(n.max(1));
            shares.push(share);
            rest = after;
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let work = || {
            let mut done = Vec::new();
            loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(share) = shares.get(i) else {
                    return done;
                };
                let mut out = Vec::new();
                let mut starts = Vec::with_capacity(share.len());
                let mut thin = Thin::default();
                for r in *share {
                    starts.push((r.start, out.len()));
                    thin.fans(&f.vertices[r.clone()], within, &mut out);
                }
                done.push((i, out, starts));
            }
        };
        let mut done: Vec<_> = std::thread::scope(|s| {
            let all: Vec<_> = (0..threads.min(shares.len()))
                .map(|_| s.spawn(work))
                .collect();
            (all.into_iter())
                .flat_map(|t| t.join().expect("thinning never panics"))
                .collect()
        });
        done.sort_by_key(|(i, _, _)| *i);
        let mut vertices = Vec::with_capacity(done.iter().map(|(_, v, _)| v.len()).sum());
        let mut starts = Vec::with_capacity(owners.len() + 1);
        for (_, v, s) in done {
            starts.extend(s.into_iter().map(|(a, b)| (a, b + vertices.len())));
            vertices.extend(v);
        }
        starts.push((f.len(), vertices.len()));
        Coarse { vertices, starts }
    }

    /// Where the whole fans' vertices `r` are here; `None` unless it
    /// starts and ends with owners.
    pub fn range(&self, r: &Range<usize>) -> Option<Range<usize>> {
        let at = |x: usize| {
            let i = self.starts.binary_search_by_key(&x, |s| s.0).ok()?;
            Some(self.starts[i].1)
        };
        Some(at(r.start)?..at(r.end)?)
    }
}

/// The thinning's buffers, kept from ring to ring.
#[derive(Default)]
struct Thin {
    ring: Vec<[f32; 2]>,
    keep: Vec<bool>,
    todo: Vec<(usize, usize, bool)>,
}

impl Thin {
    /// Adds `v`'s rings to `out`, thinned. A ring's triangles all start
    /// at its first point, each at the last one's end
    /// ([`crate::core::board::Cut`]), or backwards where the ring was
    /// turned round.
    fn fans(&mut self, v: &[[f32; 2]], within: f32, out: &mut Vec<[f32; 2]>) {
        let t = v.as_chunks::<3>().0;
        let mut i = 0;
        while let Some(&[a, p, q]) = t.get(i) {
            let forwards = t.get(i + 1).is_none_or(|n| n[0] != a || n[1] == q);
            self.ring.clear();
            self.ring
                .extend(if forwards { [a, p, q] } else { [a, q, p] });
            i += 1;
            while let Some(&[b, p, q]) = t.get(i) {
                let (from, to) = if forwards { (p, q) } else { (q, p) };
                if b != a || self.ring.last() != Some(&from) {
                    break;
                }
                self.ring.push(to);
                i += 1;
            }
            self.thin(within);
            let mut kept = (self.ring.iter().zip(&self.keep)).filter_map(|(p, k)| k.then_some(*p));
            let (Some(a), Some(mut p)) = (kept.next(), kept.next()) else {
                continue;
            };
            for q in kept {
                out.extend(if forwards { [a, p, q] } else { [a, q, p] });
                p = q;
            }
        }
    }

    /// Marks the points of the closed `ring` to keep: none dropped is
    /// further than `within` from the chord over it (Douglas and
    /// Peucker), and a ring keeps four points however small it is.
    fn thin(&mut self, within: f32) {
        let r = &self.ring;
        let n = r.len();
        self.keep.clear();
        self.keep.resize(n, n <= 4);
        if n <= 4 {
            return;
        }
        let apart = |p: [f32; 2], q: [f32; 2]| (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2);
        let far = (1..n)
            .max_by(|&i, &j| apart(r[0], r[i]).total_cmp(&apart(r[0], r[j])))
            .expect("more than four");
        self.keep[0] = true;
        self.keep[far] = true;
        self.todo.clear();
        self.todo.extend([(0, far, true), (far, n, true)]);
        while let Some((i, j, first)) = self.todo.pop() {
            if j - i < 2 {
                continue;
            }
            let (p, q) = (r[i], r[j % n]);
            let d = [q[0] - p[0], q[1] - p[1]];
            let long = (d[0] * d[0] + d[1] * d[1]).max(f32::MIN_POSITIVE);
            let (mut most, mut at) = (-1.0, i + 1);
            for (k, x) in r.iter().enumerate().take(j).skip(i + 1) {
                let x = [x[0] - p[0], x[1] - p[1]];
                let t = ((x[0] * d[0] + x[1] * d[1]) / long).clamp(0.0, 1.0);
                let off = apart(x, [t * d[0], t * d[1]]);
                if off > most {
                    (most, at) = (off, k);
                }
            }
            if first || most > within * within {
                self.keep[at] = true;
                self.todo.extend([(i, at, false), (at, j, false)]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A ring, and whether it is fanned backwards.
    type Ring = (Vec<[f32; 2]>, bool);

    /// Rings fanned as the cut fans them.
    fn fans(owners: &[(&str, &[Ring])]) -> Fans {
        let mut f = Fans {
            vertices: Vec::new(),
            owners: BTreeMap::new(),
        };
        for (name, rings) in owners {
            let start = f.vertices.len();
            for (r, turned) in *rings {
                for w in r[1..].windows(2) {
                    f.vertices.extend(if *turned {
                        [r[0], w[1], w[0]]
                    } else {
                        [r[0], w[0], w[1]]
                    });
                }
            }
            f.owners.insert((*name).into(), start..f.vertices.len());
        }
        f
    }

    fn round(at: [f32; 2], radius: f32, n: usize) -> Vec<[f32; 2]> {
        (0..n)
            .map(|i| {
                let t = i as f64 / n as f64 * std::f64::consts::TAU;
                let (s, c) = (ryu_math::sin(t) as f32, ryu_math::cos(t) as f32);
                [at[0] + radius * c, at[1] + radius * s]
            })
            .collect()
    }

    fn area(v: &[[f32; 2]]) -> f32 {
        (v.as_chunks::<3>().0.iter())
            .map(|[a, b, c]| (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))
            .sum::<f32>()
            / 2.0
    }

    #[test]
    fn a_rings_points_are_thinned_within_the_bound_and_it_winds_as_it_did() {
        let pad = round([10.0, 5.0], 0.5, 100);
        let plane = vec![[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]];
        let f = fans(&[
            ("pad", &[(pad.clone(), false)]),
            ("pour", &[(plane.clone(), false), (pad.clone(), true)]),
            ("square", &[(plane, false)]),
            ("speck", &[(round([0.0, 0.0], 0.001, 40), false)]),
        ]);
        let c = Coarse::within(&f, WITHIN);
        for (name, r) in &f.owners {
            let here = &c.vertices[c.range(r).unwrap()];
            let (whole, now) = (area(&f.vertices[r.clone()]), area(here));
            assert!(now.signum() == whole.signum(), "{name}");
            if name == "square" {
                assert_eq!(here, &f.vertices[r.clone()], "nothing to drop");
            }
            if name == "speck" {
                assert_eq!(here.len(), 6, "four points");
            }
            if name == "pad" {
                assert!(here.len() * 3 < r.len(), "{}", here.len());
                // Every point dropped is within the bound of an edge kept.
                let kept: Vec<[f32; 2]> = std::iter::once(here[0])
                    .chain(here.as_chunks::<3>().0.iter().map(|t| t[1]))
                    .chain([here[here.len() - 1]])
                    .collect();
                for p in &pad {
                    let near = (0..kept.len())
                        .map(|i| {
                            let (a, b) = (kept[i], kept[(i + 1) % kept.len()]);
                            let d = [b[0] - a[0], b[1] - a[1]];
                            let l = d[0] * d[0] + d[1] * d[1];
                            let t = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l;
                            let t = t.clamp(0.0, 1.0);
                            (p[0] - a[0] - t * d[0]).hypot(p[1] - a[1] - t * d[1])
                        })
                        .fold(f32::MAX, f32::min);
                    assert!(near <= WITHIN * 1.01, "{p:?}: {near}");
                }
            }
        }
        // Runs of owners map; a part of one doesn't.
        let all = 0..f.len();
        assert_eq!(c.range(&all), Some(0..c.vertices.len()));
        assert_eq!(c.range(&(3..f.len())), None);
        assert!(Coarse::of(&f).is_none(), "a small layer keeps one copy");
    }

    #[test]
    fn outlines_are_thinned_only_within_an_eighth_of_a_pixel() {
        assert!(enough(1280.0 / 251.0), "the scale board, whole");
        assert!(enough(31.0));
        assert!(!enough(32.0));
    }
}
