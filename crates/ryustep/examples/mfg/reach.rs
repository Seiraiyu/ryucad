// Tool access on a grid of heights. Throwaway (ryumfg 0.B, Task 6). Millimetres, f32 heights.
use rayon::prelude::*;
use ryukei::geom::{Curve, Point3, Surface, Vector3 as V};
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::topo::Body;
use std::collections::BTreeSet;
use std::time::Instant;

/// A tool may come this near, and may cut this deep: exact fits are common.
pub const ALLOW: f64 = 0.1;
/// Split of the allowance: sideways and down, within `ALLOW` together.
const SIDE: f64 = 0.095;
const DOWN: f64 = 0.03;
pub const HOLDER: f64 = 12.5;
const LOW: f32 = -1e9;

pub struct T3 { pub p: [V; 3], pub n: V, pub h: f64, pub e: f64, pub face: u32 }
pub struct M { pub t: Vec<T3>, pub e: f64, pub faults: usize, pub lo: V, pub hi: V }
fn v3(p: Point3) -> V { (p - Point3::new(0.0, 0.0, 0.0)) * 1e3 }
pub fn mesh(body: &Body, chord_mm: f64) -> M {
    let m = tessellate(body, &MeshParams { max_triangles: 8_000_000, ..MeshParams::new(chord_mm * 1e-3, 0.5) }).unwrap();
    let faces: Vec<_> = body.faces().collect();
    let bent: BTreeSet<u32> = m.edges.iter().filter(|e| !matches!(body.curve(body.edge(e.edge).unwrap().curve).unwrap(), Curve::Line(_))).flat_map(|e| e.positions.iter().copied()).collect();
    let _ = &bent;
    let (mut t, mut e) = (vec![], 0.0f64);
    let (mut lo, mut hi) = (V::new(1e9, 1e9, 1e9), V::new(-1e9, -1e9, -1e9));
    for fm in &m.faces {
        let k = faces.iter().position(|f| *f == fm.face).unwrap() as u32;
        let flat = matches!(body.surface(body.face(fm.face).unwrap().surface).unwrap(), Surface::Plane(_));
        let tol = crate::face_tol(body, fm.face) * 1e3;
        e = e.max(chord_mm + tol);
        for x in &m.triangles[fm.triangles.start as usize..fm.triangles.end as usize] {
            let c = x.map(|i| m.corners[i as usize]);
            let p = c.map(|c| v3(m.positions[c.position as usize]));
            for q in p { lo = lo.min(q); hi = hi.max(q); }
            // The height error: none on a plane but its tolerance.
            t.push(T3 { p, n: c[0].normal.get(), h: if flat { 1e-9 } else { 0.5 }, e: if flat { tol } else { chord_mm + tol }, face: k });
        }
    }
    M { t, e, faults: m.faults.len(), lo, hi }
}

struct Grid { w: usize, h: usize, d: Vec<f32> }
impl Grid {
    fn new(w: usize, h: usize, v: f32) -> Grid { Grid { w, h, d: vec![v; w * h] } }
    fn neg(&self) -> Grid { Grid { w: self.w, h: self.h, d: self.d.par_iter().map(|x| -x).collect() } }
}
/// Half-widths by row offset of the cells a disc of radius `r` (in cells)
/// round a cell's centre touches (`all`) or holds whole.
fn rows(r: f64, all: bool) -> Vec<(isize, isize)> {
    let mut out = vec![];
    let n = r.ceil() as isize + 1;
    for dy in -n..=n {
        let a = dy.abs() as f64;
        let y = if all { (a - 0.5).max(0.0) } else { a + 0.5 };
        if y > r { continue; }
        let x = (r * r - y * y).sqrt();
        let w = if all { (x + 0.5).floor() } else { (x - 0.5).floor() };
        if w >= 0.0 { out.push((dy, w as isize)); }
    }
    out
}
/// The greatest value over the disc round each cell.
fn dilate(g: &Grid, r: f64, all: bool) -> Grid {
    let rs = rows(r, all);
    let mut out = Grid::new(g.w, g.h, LOW);
    if rs.is_empty() { return out; }
    let widest = rs.iter().map(|x| x.1).max().unwrap() as usize;
    let levels = (usize::BITS - (2 * widest + 1).leading_zeros()) as usize;
    // Running maxima over 2^k cells, padded so no index leaves the row.
    let pad = widest + 1;
    let stride = g.w + 2 * pad;
    let mut m: Vec<Vec<f32>> = vec![vec![LOW; stride * g.h]];
    m[0].par_chunks_mut(stride).zip(g.d.par_chunks(g.w)).for_each(|(o, i)| o[pad..pad + g.w].copy_from_slice(i));
    for k in 1..levels {
        let half = 1usize << (k - 1);
        let mut next = vec![LOW; stride * g.h];
        next.par_chunks_mut(stride).zip(m[k - 1].par_chunks(stride)).for_each(|(o, i)| {
            for x in 0..stride - half { o[x] = i[x].max(i[x + half]); }
            o[stride - half..].copy_from_slice(&i[stride - half..]);
        });
        m.push(next);
    }
    out.d.par_chunks_mut(g.w).enumerate().for_each(|(y, o)| {
        for &(dy, w) in &rs {
            let yy = y as isize + dy;
            if yy < 0 || yy >= g.h as isize { continue; }
            let len = 2 * w as usize + 1;
            let k = (usize::BITS - 1 - len.leading_zeros()) as usize;
            let row = &m[k][yy as usize * stride..(yy as usize + 1) * stride];
            let a = &row[pad - w as usize..][..g.w];
            let b = &row[pad + w as usize + 1 - (1 << k)..][..g.w];
            for x in 0..g.w { o[x] = o[x].max(a[x]).max(b[x]); }
        }
    });
    out
}
/// Least and greatest over blocks, for whole triangles at once.
struct Pyr { l: Vec<Grid> }
impl Pyr {
    fn max(g: Grid) -> Pyr {
        let mut l = vec![g];
        while l.last().unwrap().w > 2 || l.last().unwrap().h > 2 {
            let p = l.last().unwrap();
            let (w, h) = (p.w.div_ceil(2), p.h.div_ceil(2));
            let mut n = Grid::new(w, h, LOW);
            n.d.par_chunks_mut(w).enumerate().for_each(|(y, o)| for (x, v) in o.iter_mut().enumerate() {
                for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (a, b) = (2 * x + i, 2 * y + j);
                    if a < p.w && b < p.h { *v = v.max(p.d[b * p.w + a]); }
                }
            });
            l.push(n);
        }
        Pyr { l }
    }
    fn over(&self, x0: usize, x1: usize, y0: usize, y1: usize) -> f32 {
        let span = (x1 - x0).max(y1 - y0) + 1;
        let k = ((usize::BITS - (span - 1).leading_zeros()) as usize).saturating_sub(1).min(self.l.len() - 1);
        let g = &self.l[k];
        let mut m = LOW;
        for y in y0 >> k..=y1 >> k { for x in x0 >> k..=x1 >> k { m = m.max(g.d[y * g.w + x]); } }
        m
    }
}

pub const AXES: [&str; 6] = ["+x", "-x", "+y", "-y", "+z", "-z"];
/// A point in the frame of a direction: two across, then the height.
fn turn(k: usize, p: V) -> V {
    match k { 0 => V::new(p.y, p.z, p.x), 1 => V::new(p.z, p.y, -p.x), 2 => V::new(p.z, p.x, p.y), 3 => V::new(p.x, p.z, -p.y), 4 => p, _ => V::new(p.y, p.x, -p.z) }
}
/// Clips a polygon to `n·p <= d` along one axis.
fn clip(poly: &mut Vec<V>, buf: &mut Vec<V>, axis: usize, sign: f64, d: f64) {
    let f = |p: &V| sign * if axis == 0 { p.x } else { p.y } - d;
    buf.clear();
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let (fa, fb) = (f(&a), f(&b));
        if fa <= 0.0 { buf.push(a); }
        if (fa < 0.0 && fb > 0.0) || (fa > 0.0 && fb < 0.0) { buf.push(a + (b - a) * (fa / (fa - fb))); }
    }
    std::mem::swap(poly, buf);
}
#[derive(Clone, Copy, Default, Debug)]
pub struct Area { pub reached: f64, pub blocked: f64, pub open: f64 }
#[derive(Default, Debug, Clone)]
pub struct Times { pub grid: f64, pub tool: f64, pub verdict: f64 }
pub struct Ask { pub at: V, pub dir: usize, pub tool: usize }

pub struct Out { pub area: Vec<Vec<Area>>, pub best: Vec<Area>, pub cell: f64, pub times: Times, pub asked: Vec<String>, pub why: [f64; 3], pub open_faces: Vec<(f64, u32, usize, usize)>, pub down: Vec<Vec<Area>> }

/// `tools`: diameter and length. Areas by direction and tool.
pub fn run(m: &M, tools: &[(f64, f64)], cell: f64, asks: &[Ask]) -> Out {
    let s = cell;
    let nf = m.t.iter().map(|t| t.face).max().unwrap() as usize + 1;
    let mut out = Out { area: vec![vec![Area::default(); tools.len()]; 6], best: vec![], cell: s, times: Times::default(), asked: vec![String::new(); asks.len()], why: [0.0; 3], open_faces: vec![], down: vec![vec![Area::default(); tools.len()]; 6] };
    let rmax = tools.iter().map(|t| t.0 * 0.5).fold(0.0, f64::max);
    for k in 0..6 {
        let t0 = Instant::now();
        let (a, b) = (turn(k, m.lo), turn(k, m.hi));
        let (lo, hi) = (a.min(b), a.max(b));
        let pad = rmax + 0.2 + 3.0 * s;
        // Cells are laid so their centres fall on the part's middle.
        let (w, h) = ((((hi.x - lo.x) * 0.5 + pad) / s).ceil() as usize * 2 + 1, (((hi.y - lo.y) * 0.5 + pad) / s).ceil() as usize * 2 + 1);
        let (ox, oy) = ((lo.x + hi.x) * 0.5 - w as f64 * 0.5 * s, (lo.y + hi.y) * 0.5 - h as f64 * 0.5 * s);
        // The greatest height over each cell, in bands of rows.
        let band = 32usize;
        let mut bins: Vec<Vec<u32>> = vec![vec![]; h.div_ceil(band)];
        let tri: Vec<[V; 3]> = m.t.iter().map(|t| t.p.map(|p| turn(k, p))).collect();
        let up: Vec<f64> = m.t.iter().map(|t| turn(k, t.n).z).collect();
        for (i, p) in tri.iter().enumerate() {
            // A face that surely faces down lies under one that doesn't.
            if up[i] < -(m.t[i].h.sin() + 1e-3) { continue; }
            let (y0, y1) = (p[0].y.min(p[1].y).min(p[2].y), p[0].y.max(p[1].y).max(p[2].y));
            let (j0, j1) = (((y0 - oy) / s) as usize / band, ((y1 - oy) / s) as usize / band);
            for bin in &mut bins[j0..=j1] { bin.push(i as u32); }
        }
        let mut top = Grid::new(w, h, LOW);
        let mut bot = Grid::new(w, h, LOW);
        top.d.par_chunks_mut(w * band).zip(bot.d.par_chunks_mut(w * band)).zip(&bins).enumerate().for_each(|(bi, ((top, bot), bin))| {
            let (mut strip, mut q, mut buf) = (vec![], vec![], vec![]);
            for &i in bin {
                let p = &tri[i as usize];
                let e = m.t[i as usize].e as f32 + 1e-4;
                let y0 = p[0].y.min(p[1].y).min(p[2].y);
                let y1 = p[0].y.max(p[1].y).max(p[2].y);
                let j0 = (((y0 - oy) / s) as usize).max(bi * band);
                let j1 = (((y1 - oy) / s) as usize).min(bi * band + top.len() / w - 1);
                let n = (p[1] - p[0]).cross(p[2] - p[0]);
                for j in j0..=j1 {
                    let (l, u) = (oy + j as f64 * s, oy + (j + 1) as f64 * s);
                    strip.clear(); strip.extend_from_slice(p);
                    clip(&mut strip, &mut buf, 1, -1.0, -l);
                    if strip.is_empty() { continue; }
                    clip(&mut strip, &mut buf, 1, 1.0, u);
                    if strip.is_empty() { continue; }
                    let x0 = strip.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
                    let x1 = strip.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
                    let (i0, i1) = (((x0 - ox) / s) as usize, (((x1 - ox) / s) as usize).min(w - 1));
                    let row = (j - bi * band) * w;
                    let mut put = |x: usize, z: f64| {
                        let z = z as f32;
                        if z + e > top[row + x] { top[row + x] = z + e; }
                        if z - e > bot[row + x] { bot[row + x] = z - e; }
                    };
                    if i0 == i1 { put(i0, strip.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max)); continue; }
                    // Cells the strip crosses whole take the plane's corners.
                    let full = |y: f64| {
                        let mut r = (f64::INFINITY, f64::NEG_INFINITY);
                        for c in 0..3 {
                            let (a, b) = (p[c], p[(c + 1) % 3]);
                            if (a.y - y) * (b.y - y) <= 0.0 && a.y != b.y { let x = a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y); r = (r.0.min(x), r.1.max(x)); }
                        }
                        r
                    };
                    let (ra, rb) = (full(l), full(u));
                    let (fa, fb) = (ra.0.max(rb.0), ra.1.min(rb.1));
                    for x in i0..=i1 {
                        let (cl, cu) = (ox + x as f64 * s, ox + (x + 1) as f64 * s);
                        if n.z.abs() > 1e-12 && cl >= fa && cu <= fb {
                            let z = |x: f64, y: f64| p[0].z - (n.x * (x - p[0].x) + n.y * (y - p[0].y)) / n.z;
                            put(x, z(cl, l).max(z(cu, l)).max(z(cl, u)).max(z(cu, u)));
                            continue;
                        }
                        q.clear(); q.extend_from_slice(&strip);
                        clip(&mut q, &mut buf, 0, -1.0, -cl);
                        if q.is_empty() { continue; }
                        clip(&mut q, &mut buf, 0, 1.0, cu);
                        if !q.is_empty() { put(x, q.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max)); }
                    }
                }
            }
        });
        out.times.grid += t0.elapsed().as_secs_f64();
        let t0 = Instant::now();
        // The holder, on cells eight times as wide.
        let c8 = 8usize;
        let coarse = |g: &Grid| {
            let (cw, ch) = (w.div_ceil(c8), h.div_ceil(c8));
            let mut o = Grid::new(cw, ch, LOW);
            o.d.par_chunks_mut(cw).enumerate().for_each(|(y, o)| for yy in y * c8..((y + 1) * c8).min(h) { for x in 0..w { let v = g.d[yy * w + x]; if v > o[x / c8] { o[x / c8] = v; } } });
            o
        };
        let half8 = core::f64::consts::FRAC_1_SQRT_2;
        let hold_hi = dilate(&coarse(&top), (HOLDER + m.e) / (s * c8 as f64) + half8, true);
        let hold_lo = dilate(&coarse(&bot), (HOLDER - m.e) / (s * c8 as f64) - half8, false);
        let half = core::f64::consts::FRAC_1_SQRT_2;
        let maps: Vec<(Pyr, Pyr, Pyr, Pyr)> = tools.iter().map(|&(d, len)| {
            let r = d * 0.5;
            // Where the tip may surely go, and the lowest it could ever go.
            let mut hi = dilate(&top, (r - ALLOW + m.e) / s, true);
            let mut lo = dilate(&bot, (r - m.e) / s - half, false);
            let (lh, ll) = ((len + ALLOW) as f32, len as f32);
            for (g, hold, l) in [(&mut hi, &hold_hi, lh), (&mut lo, &hold_lo, ll)] {
                g.d.par_chunks_mut(w).enumerate().for_each(|(y, o)| for (x, v) in o.iter_mut().enumerate() {
                    *v = -v.max(hold.d[(y / c8) * hold.w + x / c8] - l);
                });
            }
            // The best position near each cell: negated, so a dilation.
            let near = dilate(&hi, (r + SIDE - m.e) / s, false);
            let ever = dilate(&lo, (r + m.e) / s + half, true);
            // `max` of the height the tip surely gets down to; and, negated, of the lowest.
            // The third is the least of the first: where nothing under a piece
            // could settle it, splitting it is wasted.
            let best = near.neg();
            let never = ever.neg();
            (Pyr::max(best), Pyr::max(ever), Pyr::max(near), Pyr::max(never))
        }).collect();
        out.times.tool += t0.elapsed().as_secs_f64();
        let t0 = Instant::now();
        // One piece: 1 reached, -1 blocked, 0 neither.
        let judge = |p: &[V; 3], e: f64, i: usize| -> i8 {
            let (l, u) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
            let c = |x: f64, o: f64, n: usize| (((x - o) / s).max(0.0) as usize).min(n - 1);
            let (x0, x1, y0, y1) = (c(l.x - m.e, ox, w), c(u.x + m.e, ox, w), c(l.y - m.e, oy, h), c(u.y + m.e, oy, h));
            if maps[i].0.over(x0, x1, y0, y1) as f64 <= l.z - e + DOWN { return 1; }
            if -maps[i].1.over(x0, x1, y0, y1) as f64 > u.z + e + 1e-3 { return -1; }
            let may_reach = -maps[i].2.over(x0, x1, y0, y1) as f64 <= u.z - e + DOWN;
            let may_block = maps[i].3.over(x0, x1, y0, y1) as f64 > l.z + e + 1e-3;
            if may_reach || may_block { 0 } else { 2 }
        };
        for i in 0..tools.len() {
            let got: Vec<(Area, bool)> = m.t.par_iter().enumerate().map(|(j, t)| {
                let mut a = Area::default();
                let full = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).length() * 0.5;
                if up[j] < -(t.h.sin() + 1e-6) { a.blocked = full; return (a, true); }
                let mut stack = vec![(tri[j], full)];
                while let Some((p, ar)) = stack.pop() {
                    match judge(&p, t.e, i) { 1 => { a.reached += ar; continue; } -1 => { a.blocked += ar; continue; } 2 => { a.open += ar; continue; } _ => {} }
                    let l = [0, 1, 2].map(|i| (p[(i + 1) % 3] - p[i]).length());
                    let k = if l[0] >= l[1] && l[0] >= l[2] { 0 } else if l[1] >= l[2] { 1 } else { 2 };
                    if l[k] < 2.0 * s { a.open += ar; continue; }
                    let q = (p[k] + p[(k + 1) % 3]) * 0.5;
                    stack.push(([p[k], q, p[(k + 2) % 3]], ar * 0.5));
                    stack.push(([q, p[(k + 1) % 3], p[(k + 2) % 3]], ar * 0.5));
                }
                (a, false)
            }).collect();
            let o = &mut out.area[k][i];
            let mut by = vec![0.0; nf];
            for (j, (a, down)) in got.iter().enumerate() {
                o.reached += a.reached; o.blocked += a.blocked; o.open += a.open;
                by[m.t[j].face as usize] += a.open;
                if *down { out.down[k][i].blocked += a.blocked; }
                // Why it is open: a wall, a curved face, or a floor or slope.
                out.why[if up[j].abs() < 0.17 { 0 } else if m.t[j].h > 0.1 { 1 } else { 2 }] += a.open;
            }
            for (f, a) in by.iter().enumerate() { if *a > 0.0 { out.open_faces.push((*a, f as u32, k, i)); } }
        }
        for (q, a) in asks.iter().enumerate().filter(|a| a.1.dir == k) {
            // The faces round the point: a face pointing away is blocked.
            let p = turn(k, a.at);
            let on: Vec<usize> = (0..tri.len()).filter(|&j| { let c = near(p, &tri[j]); (c - p).length() < 0.02 }).collect();
            let down = !on.is_empty() && on.iter().all(|&j| up[j] < -(m.t[j].h.sin() + 1e-6));
            out.asked[q] = if on.is_empty() { "no surface there" } else if down { "blocked" } else { match judge(&[p; 3], 0.0, a.tool) { 1 => "reached", -1 => "blocked", _ => "undecided" } }.into();
        }
        out.times.verdict += t0.elapsed().as_secs_f64();
    }
    out.open_faces.sort_by(|a, b| b.0.total_cmp(&a.0));
    out
}
use crate::thick::near;
