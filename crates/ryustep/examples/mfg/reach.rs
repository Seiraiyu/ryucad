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
/// The greater of each cell and two others; no value is ever NaN.
fn raise_any(o: &mut [f32], a: &[f32], b: &[f32]) {
    for ((o, a), b) in o.iter_mut().zip(a).zip(b) { *o = o.max(*a).max(*b); }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
unsafe fn raise_avx(o: &mut [f32], a: &[f32], b: &[f32]) {
    use core::arch::x86_64::*;
    let n = o.len();
    assert!(a.len() >= n && b.len() >= n);
    let mut i = 0;
    while i + 8 <= n {
        unsafe {
            let m = _mm256_max_ps(_mm256_loadu_ps(a.as_ptr().add(i)), _mm256_loadu_ps(b.as_ptr().add(i)));
            let p = o.as_mut_ptr().add(i);
            _mm256_storeu_ps(p, _mm256_max_ps(_mm256_loadu_ps(p), m));
        }
        i += 8;
    }
    raise_any(&mut o[i..], &a[i..n], &b[i..n]);
}
fn raise(o: &mut [f32], a: &[f32], b: &[f32]) {
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx") { return unsafe { raise_avx(o, a, b) }; }
    raise_any(o, a, b)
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
            raise(&mut o[..stride - half], &i[..stride - half], &i[half..]);
            o[stride - half..].copy_from_slice(&i[stride - half..]);
        });
        m.push(next);
    }
    out.d.par_chunks_mut(g.w).enumerate().for_each(|(y, o)| {
        // Columns that stay in the cache across the disc's rows.
        for (c, o) in o.chunks_mut(1024).enumerate() {
            let c = c * 1024;
            for &(dy, w) in &rs {
                let yy = y as isize + dy;
                if yy < 0 || yy >= g.h as isize { continue; }
                let len = 2 * w as usize + 1;
                let k = (usize::BITS - 1 - len.leading_zeros()) as usize;
                let row = &m[k][yy as usize * stride..(yy as usize + 1) * stride];
                raise(o, &row[pad - w as usize + c..], &row[pad + w as usize + 1 - (1 << k) + c..]);
            }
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
/// A window of cells: its first corner, its size and the cell.
#[derive(Clone, Copy)]
struct Win { ox: f64, oy: f64, w: usize, h: usize, s: f64 }
/// One direction's triangles.
struct Dir<'a> { m: &'a M, tri: Vec<[V; 3]>, up: Vec<f64> }
/// The greatest height over each cell, as an upper and a lower bound, of
/// the listed triangles: rows `j0..j1` of the window.
fn raster(d: &Dir, list: &[u32], g: &Win, rows: std::ops::Range<usize>, top: &mut [f32], bot: &mut [f32]) {
    let Win { ox, oy, w, s, .. } = *g;
    let (mut strip, mut q, mut buf) = (vec![], vec![], vec![]);
    for &i in list {
        let p = &d.tri[i as usize];
        let e = d.m.t[i as usize].e as f32 + 1e-4;
        let (y0, y1) = (p[0].y.min(p[1].y).min(p[2].y), p[0].y.max(p[1].y).max(p[2].y));
        let j0 = (((y0 - oy) / s).max(0.0) as usize).max(rows.start);
        let j1 = (((y1 - oy) / s).floor() as isize).min(rows.end as isize - 1);
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        for j in j0 as isize..=j1 {
            let j = j as usize;
            let (l, u) = (oy + j as f64 * s, oy + (j + 1) as f64 * s);
            strip.clear(); strip.extend_from_slice(p);
            clip(&mut strip, &mut buf, 1, -1.0, -l);
            if strip.is_empty() { continue; }
            clip(&mut strip, &mut buf, 1, 1.0, u);
            if strip.is_empty() { continue; }
            let x0 = strip.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
            let x1 = strip.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
            if x1 < ox || x0 >= ox + w as f64 * s { continue; }
            let (i0, i1) = (((x0 - ox) / s).max(0.0) as usize, (((x1 - ox) / s) as usize).min(w - 1));
            let row = (j - rows.start) * w;
            let mut put = |x: usize, z: f64| {
                let z = z as f32;
                if z + e > top[row + x] { top[row + x] = z + e; }
                if z - e > bot[row + x] { bot[row + x] = z - e; }
            };
            if i0 == i1 && x0 >= ox { put(i0, strip.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max)); continue; }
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
}
/// The holder's lowest tip heights on a coarse grid of its own: sure, and ever.
struct Hold { g: Win, hi: Grid, lo: Grid }
impl Hold {
    /// The greatest over the cells a cell of another window touches.
    fn at(&self, x: f64, y: f64, half: f64) -> (f32, f32) {
        let c = |v: f64, o: f64, n: usize| (((v - o) / self.g.s).max(0.0) as usize).min(n - 1);
        let (x0, x1, y0, y1) = (c(x - half, self.g.ox, self.g.w), c(x + half, self.g.ox, self.g.w), c(y - half, self.g.oy, self.g.h), c(y + half, self.g.oy, self.g.h));
        // `hi` must hold everywhere under the cell; `lo` anywhere, so its least.
        let (mut a, mut b) = (LOW, f32::INFINITY);
        for y in y0..=y1 { for x in x0..=x1 { a = a.max(self.hi.d[y * self.g.w + x]); b = b.min(self.lo.d[y * self.g.w + x]); } }
        (a, b)
    }
}
/// What a tool surely gets down to near each cell, and the lowest it ever could.
struct Map { g: Win, me: f64, hi: Grid, lo: Grid, sure: Pyr, unsure: Pyr, ever: Pyr, never: Pyr }
impl Map {
    /// At one position: 1 the grid shows the tip gets down to `t`, -1 that it can't, 0 neither.
    fn quick(&self, x: f64, y: f64, t: f64) -> i8 {
        let g = &self.g;
        let c = |v: f64, o: f64, n: usize| (((v - o) / g.s).max(0.0) as usize).min(n - 1);
        let i = c(y, g.oy, g.h) * g.w + c(x, g.ox, g.w);
        if -self.hi.d[i] as f64 <= t { 1 } else if -self.lo.d[i] as f64 > t { -1 } else { 0 }
    }
    fn of(g: Win, me: f64, top: &Grid, bot: &Grid, hold: &Hold, d: f64, len: f64) -> Map {
        let (s, r, half) = (g.s, d * 0.5, core::f64::consts::FRAC_1_SQRT_2);
        let mut hi = dilate(top, (r - ALLOW + me) / s, true);
        let mut lo = dilate(bot, (r - me) / s - half, false);
        let (lh, ll) = ((len + ALLOW) as f32, len as f32);
        // Rows of the holder's own cells are far coarser: look each one up once.
        hi.d.par_chunks_mut(g.w).zip(lo.d.par_chunks_mut(g.w)).enumerate().for_each(|(y, (a, b))| {
            let cy = g.oy + (y as f64 + 0.5) * s;
            let mut x = 0;
            while x < g.w {
                let run = 4.min(g.w - x);
                let (p, q) = hold.at(g.ox + (x as f64 + run as f64 * 0.5) * s, cy, run as f64 * 0.5 * s);
                for i in x..x + run { a[i] = -a[i].max(p - lh); b[i] = -b[i].max(q - ll); }
                x += run;
            }
        });
        let near = dilate(&hi, (r + SIDE - me) / s, false);
        let ever = dilate(&lo, (r + me) / s + half, true);
        let (best, never) = (near.neg(), ever.neg());
        Map { g, me, hi, lo, sure: Pyr::max(best), unsure: Pyr::max(near), ever: Pyr::max(ever), never: Pyr::max(never) }
    }
    /// 1 reached, -1 blocked, 0 mixed, 2 nothing under it could be settled.
    fn judge(&self, p: &[V; 3], e: f64) -> i8 {
        let g = &self.g;
        let (l, u) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
        let c = |x: f64, o: f64, n: usize| (((x - o) / g.s).max(0.0) as usize).min(n - 1);
        let (x0, x1, y0, y1) = (c(l.x - self.me, g.ox, g.w), c(u.x + self.me, g.ox, g.w), c(l.y - self.me, g.oy, g.h), c(u.y + self.me, g.oy, g.h));
        if self.sure.over(x0, x1, y0, y1) as f64 <= l.z - e + DOWN { return 1; }
        if -self.ever.over(x0, x1, y0, y1) as f64 > u.z + e + 1e-3 { return -1; }
        let may = -self.unsure.over(x0, x1, y0, y1) as f64 <= u.z - e + DOWN || self.never.over(x0, x1, y0, y1) as f64 > l.z + e + 1e-3;
        if may { 0 } else { 2 }
    }
    /// Settles a piece as far as splitting to `least` goes; the rest is handed on.
    fn settle(&self, p: [V; 3], ar: f64, e: f64, least: f64, a: &mut Area, rest: &mut dyn FnMut([V; 3], f64)) {
        let mut stack = vec![(p, ar)];
        while let Some((p, ar)) = stack.pop() {
            let v = self.judge(&p, e);
            if v == 1 { a.reached += ar; continue; }
            if v == -1 { a.blocked += ar; continue; }
            let l = [0, 1, 2].map(|i| (p[(i + 1) % 3] - p[i]).length());
            let k = if l[0] >= l[1] && l[0] >= l[2] { 0 } else if l[1] >= l[2] { 1 } else { 2 };
            if l[k] < least { rest(p, ar); continue; }
            let q = (p[k] + p[(k + 1) % 3]) * 0.5;
            stack.push(([p[k], q, p[(k + 2) % 3]], ar * 0.5));
            stack.push(([q, p[(k + 1) % 3], p[(k + 2) % 3]], ar * 0.5));
        }
    }
}
/// Triangles by the ground they stand on, to test one tool position exactly.
struct Bins { g: Win, at: Vec<Vec<u32>>, top: Vec<f64> }
impl Bins {
    fn of(d: &Dir, lo: V, hi: V, s: f64) -> Bins {
        let g = full_window(lo, hi, s, s);
        let mut b = Bins { g, at: vec![vec![]; g.w * g.h], top: vec![f64::NEG_INFINITY; g.w * g.h] };
        let (mut strip, mut buf) = (vec![], vec![]);
        for (i, p) in d.tri.iter().enumerate() {
            if d.up[i] < -(d.m.t[i].h.sin() + 1e-3) { continue; }
            let (l, u) = (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
            let c = |v: f64, o: f64| ((v - o) / s) as usize;
            for y in c(l.y, g.oy)..=c(u.y, g.oy) {
                // Only the bins of this row the triangle crosses, a hair wide.
                let (y0, y1) = (g.oy + y as f64 * s - 1e-6, g.oy + (y + 1) as f64 * s + 1e-6);
                strip.clear(); strip.extend_from_slice(p);
                clip(&mut strip, &mut buf, 1, -1.0, -y0);
                if !strip.is_empty() { clip(&mut strip, &mut buf, 1, 1.0, y1); }
                if strip.is_empty() { continue; }
                let x0 = strip.iter().map(|p| p.x).fold(f64::INFINITY, f64::min) - 1e-6;
                let x1 = strip.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max) + 1e-6;
                for x in c(x0, g.ox)..=c(x1, g.ox) {
                let k = y * g.w + x;
                b.at[k].push(i as u32);
                b.top[k] = b.top[k].max(u.z + d.m.t[i].e);
            } }
        }
        let z = |i: u32| { let p = &d.tri[i as usize]; p[0].z.max(p[1].z).max(p[2].z) + d.m.t[i as usize].e };
        for l in &mut b.at { l.sort_by(|a, b| z(*b).total_cmp(&z(*a)).then(a.cmp(b))); }
        b
    }
    /// Whether nothing stands above height `t` nearer than `r` to `c`.
    fn clear(&self, d: &Dir, c: V, r: f64, t: f64) -> bool {
        let g = &self.g;
        let k = |v: f64, o: f64, n: usize| (((v - o) / g.s).max(0.0) as usize).min(n - 1);
        for y in k(c.y - r, g.oy, g.h)..=k(c.y + r, g.oy, g.h) { for x in k(c.x - r, g.ox, g.w)..=k(c.x + r, g.ox, g.w) {
            let b = y * g.w + x;
            if self.top[b] <= t { continue; }
            TRIED[2].fetch_add(self.at[b].len() as u64, std::sync::atomic::Ordering::Relaxed);
            for &i in &self.at[b] {
                let p = &d.tri[i as usize];
                let h = t - d.m.t[i as usize].e;
                // Highest first, so nothing after this stands above it either.
                if p[0].z.max(p[1].z).max(p[2].z) + d.m.t[i as usize].e <= t { break; }
                if p[0].x.min(p[1].x).min(p[2].x) >= c.x + r || p[0].x.max(p[1].x).max(p[2].x) <= c.x - r || p[0].y.min(p[1].y).min(p[2].y) >= c.y + r || p[0].y.max(p[1].y).max(p[2].y) <= c.y - r { continue; }
                if above(p, h, c) < r { return false; }
            }
        } }
        true
    }
}
/// How far, across, a point is from the part of a triangle above a height.
fn above(p: &[V; 3], h: f64, c: V) -> f64 {
    let mut q = [V::new(0.0, 0.0, 0.0); 4];
    let mut n = 0;
    for i in 0..3 {
        let (a, b) = (p[i], p[(i + 1) % 3]);
        if a.z >= h { q[n] = a; n += 1; }
        if (a.z - h) * (b.z - h) < 0.0 { q[n] = a + (b - a) * ((h - a.z) / (b.z - a.z)); n += 1; }
    }
    let (mut best, mut pos, mut neg) = (f64::INFINITY, false, false);
    for i in 0..n {
        let (a, b) = (q[i], q[(i + 1) % n]);
        let (ux, uy, vx, vy) = (b.x - a.x, b.y - a.y, c.x - a.x, c.y - a.y);
        let l = ux * ux + uy * uy;
        let s = if l > 0.0 { ((vx * ux + vy * uy) / l).clamp(0.0, 1.0) } else { 0.0 };
        best = best.min((vx - ux * s).hypot(vy - uy * s));
        let x = ux * vy - uy * vx;
        pos |= x > 0.0; neg |= x < 0.0;
    }
    if n > 2 && pos != neg { 0.0 } else { best }
}
/// Whether one tool position, tried exactly, surely reaches a whole piece:
/// against it, over it, and a radius off it eight ways.
fn witness(d: &Dir, map: &Map, bins: &Bins, hold: &Hold, p: &[V; 3], e: f64, dia: f64, len: f64) -> bool {
    let (r, me) = (dia * 0.5, d.m.e);
    let c = (p[0] + p[1] + p[2]) * (1.0 / 3.0);
    let t = p[0].z.min(p[1].z).min(p[2].z) - e + DOWN;
    let n = (p[1] - p[0]).cross(p[2] - p[0]);
    let across = n.x.hypot(n.y);
    let wall = across > 0.5 * n.length();
    let mut at = |x: f64, y: f64| {
        let c = V::new(x, y, 0.0);
        if p.iter().any(|q| (q.x - x).hypot(q.y - y) > r + SIDE - me) { return false; }
        match map.quick(x, y, t) { 1 => return true, -1 => return false, _ => {} }
        if hold.at(x, y, 1e-6).0 as f64 - (len + ALLOW) > t { return false; }
        TRIED[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        bins.clear(d, c, r - ALLOW + me, t)
    };
    if across > 1e-9 && at(c.x + n.x / across * r, c.y + n.y / across * r) { return true; }
    if wall { return false; }
    if at(c.x, c.y) { return true; }
    let k = core::f64::consts::FRAC_1_SQRT_2;
    [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (k, k), (k, -k), (-k, k), (-k, -k)].iter().any(|u| at(c.x + u.0 * r * 0.98, c.y + u.1 * r * 0.98))
}
fn full_window(lo: V, hi: V, pad: f64, s: f64) -> Win {
    let n = |a: f64, b: f64| (((b - a) * 0.5 + pad) / s).ceil() as usize * 2 + 1;
    let (w, h) = (n(lo.x, hi.x), n(lo.y, hi.y));
    Win { ox: (lo.x + hi.x) * 0.5 - w as f64 * 0.5 * s, oy: (lo.y + hi.y) * 0.5 - h as f64 * 0.5 * s, w, h, s }
}
/// A whole window's two grids, in bands of rows on every thread.
fn grids(d: &Dir, g: &Win) -> (Grid, Grid) {
    let band = 32usize;
    let mut bins: Vec<Vec<u32>> = vec![vec![]; g.h.div_ceil(band)];
    for (i, p) in d.tri.iter().enumerate() {
        // A face that surely faces down lies under one that doesn't.
        if d.up[i] < -(d.m.t[i].h.sin() + 1e-3) { continue; }
        let (y0, y1) = (p[0].y.min(p[1].y).min(p[2].y), p[0].y.max(p[1].y).max(p[2].y));
        for bin in &mut bins[((y0 - g.oy) / g.s) as usize / band..=((y1 - g.oy) / g.s) as usize / band] { bin.push(i as u32); }
    }
    let (mut top, mut bot) = (Grid::new(g.w, g.h, LOW), Grid::new(g.w, g.h, LOW));
    top.d.par_chunks_mut(g.w * band).zip(bot.d.par_chunks_mut(g.w * band)).zip(&bins).enumerate().for_each(|(b, ((t, l), bin))| {
        let rows = b * band..b * band + t.len() / g.w;
        raster(d, bin, g, rows, t, l);
    });
    (top, bot)
}

pub static CLK: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];
pub static TRIED: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];
pub static CELLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub struct Ask { pub at: V, pub dir: usize, pub tool: usize }
#[derive(Default, Debug, Clone)]
pub struct Times { pub grid: f64, pub tool: f64, pub verdict: f64, pub fine: f64 }
pub struct Out { pub area: Vec<Vec<Area>>, pub cells: (f64, f64), pub times: Times, pub asked: Vec<String>, pub why: [f64; 3], pub open_faces: Vec<(f64, u32, usize, usize)>, pub tiles: usize, pub sent: f64 }

/// `tools`: diameter and length. Areas by direction and tool. A coarse grid
/// over the whole part settles what it can; tiles of fine cells the rest.
pub fn run(m: &M, tools: &[(f64, f64)], coarse: f64, fine: f64, asks: &[Ask]) -> Out {
    let nf = m.t.iter().map(|t| t.face).max().unwrap() as usize + 1;
    let mut out = Out { area: vec![vec![Area::default(); tools.len()]; 6], cells: (coarse, fine), times: Times::default(), asked: vec![String::new(); asks.len()], why: [0.0; 3], open_faces: vec![], tiles: 0, sent: 0.0 };
    let rmax = tools.iter().map(|t| t.0 * 0.5).fold(0.0, f64::max);
    for k in 0..6 {
        let t0 = Instant::now();
        let (a, b) = (turn(k, m.lo), turn(k, m.hi));
        let (lo, hi) = (a.min(b), a.max(b));
        let d = Dir { m, tri: m.t.iter().map(|t| t.p.map(|p| turn(k, p))).collect(), up: m.t.iter().map(|t| turn(k, t.n).z).collect() };
        let g = full_window(lo, hi, rmax + 0.2 + 3.0 * coarse, coarse);
        let (top, bot) = grids(&d, &g);
        let half = core::f64::consts::FRAC_1_SQRT_2;
        let hg = full_window(lo, hi, rmax + 1.0 + 3.0 * coarse.max(0.25), coarse.max(0.25));
        let (ht, hb) = grids(&d, &hg);
        let hold = Hold { g: hg, hi: dilate(&ht, (HOLDER + m.e) / hg.s + half, true), lo: dilate(&hb, (HOLDER - m.e) / hg.s - half, false) };
        out.times.grid += t0.elapsed().as_secs_f64();
        let t0 = Instant::now();
        if std::env::var("WHY").is_ok() { eprintln!("grids {:?} tris {}", t0.elapsed(), m.t.len()); }
        let bins = Bins::of(&d, lo, hi, std::env::var("BIN").map_or((coarse * 4.0).max(0.8), |v| v.parse().unwrap()));
        if std::env::var("WHY").is_ok() { eprintln!("bins {:?} held {}", t0.elapsed(), bins.at.iter().map(|b| b.len()).sum::<usize>()); }
        let maps: Vec<Map> = tools.iter().map(|&(dia, len)| Map::of(g, m.e, &top, &bot, &hold, dia, len)).collect();
        out.times.tool += t0.elapsed().as_secs_f64();
        let t0 = Instant::now();
        let tile = 16.0f64;
        let mut todo: Vec<std::collections::BTreeMap<(i32, i32), Vec<(u32, [V; 3], f64)>>> = vec![Default::default(); tools.len()];
        let mut by = vec![vec![0.0; nf]; tools.len()];
        for i in 0..tools.len() {
            let got: Vec<(Area, Vec<([V; 3], f64)>)> = m.t.par_iter().enumerate().map(|(j, t)| {
                let mut a = Area::default();
                let full = (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).length() * 0.5;
                if d.up[j] < -(t.h.sin() + 1e-6) { a.blocked = full; return (a, vec![]); }
                let mut rest = vec![];
                // One tool position covers a strip about this wide, whatever its height.
                let wide = 2.0 * (tools[i].0 * 0.5 * SIDE * 1.5).sqrt();
                let least = std::env::var("LEAST").map_or((3.0 * coarse).clamp(0.3, 1.0), |v| v.parse().unwrap());
                let mut hard = vec![(d.tri[j], full)];
                while let Some((p, ar)) = hard.pop() {
                    TRIED[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    match maps[i].judge(&p, t.e) { 1 => { a.reached += ar; continue; } -1 => { a.blocked += ar; continue; } _ => {} }
                    let l = [0, 1, 2].map(|i| { let e = p[(i + 1) % 3] - p[i]; (e.x.hypot(e.y), e.length()) });
                    let big = |l: [f64; 3]| if l[0] >= l[1] && l[0] >= l[2] { 0 } else if l[1] >= l[2] { 1 } else { 2 };
                    let mut k = big(l.map(|l| l.0));
                    if l[k].0 <= wide {
                        if witness(&d, &maps[i], &bins, &hold, &p, t.e, tools[i].0, tools[i].1) { a.reached += ar; continue; }
                        k = big(l.map(|l| l.1));
                        if l[k].1 < least { rest.push((p, ar)); continue; }
                    }
                    let q = (p[k] + p[(k + 1) % 3]) * 0.5;
                    hard.push(([p[k], q, p[(k + 2) % 3]], ar * 0.5));
                    hard.push(([q, p[(k + 1) % 3], p[(k + 2) % 3]], ar * 0.5));
                }
                (a, rest)
            }).collect();
            for (j, (a, rest)) in got.into_iter().enumerate() {
                let o = &mut out.area[k][i];
                o.reached += a.reached; o.blocked += a.blocked;
                for (p, ar) in rest {
                    out.sent += ar;
                    if fine <= 0.0 {
                        o.open += ar; by[i][m.t[j].face as usize] += ar;
                        out.why[if d.up[j].abs() < 0.17 { 0 } else if m.t[j].h > 0.1 { 1 } else { 2 }] += ar;
                        continue;
                    }
                    let c = (p[0] + p[1] + p[2]) * (1.0 / 3.0);
                    todo[i].entry(((c.x / tile).floor() as i32, (c.y / tile).floor() as i32)).or_default().push((j as u32, p, ar));
                }
            }
        }
        if fine <= 0.0 { for i in 0..tools.len() { for (f, a) in by[i].iter().enumerate() { if *a > 0.0 { out.open_faces.push((*a, f as u32, k, i)); } } } }
        out.times.verdict += t0.elapsed().as_secs_f64();
        if std::env::var("WHY").is_ok() { eprintln!("{} tris {} {:?} pieces, positions, triangles {TRIED:?} left {:.0}", AXES[k], m.t.len(), out.times, out.sent); }
        let t0 = Instant::now();
        let here: Vec<(usize, &Ask)> = asks.iter().enumerate().filter(|a| a.1.dir == k).collect();
        for (q, a) in &here {
            let p = turn(k, a.at);
            if fine <= 0.0 {
                // A small piece round the point, judged as the areas are; every
                // face there has to agree, or the point is on an edge: any reached is.
                let vs: Vec<i8> = (0..d.tri.len()).filter(|&j| (near(p, &d.tri[j]) - p).length() < 0.02).map(|j| {
                    if d.up[j] < -(m.t[j].h.sin() + 1e-6) { return -1; }
                    let size = d.tri[j].iter().map(|v| (*v - p).length()).fold(0.0, f64::max);
                    let piece = d.tri[j].map(|v| p + (v - p) * (0.15 / size).min(1.0));
                    let v = maps[a.tool].judge(&piece, m.t[j].e);
                    if v.abs() == 1 { return v; }
                    witness(&d, &maps[a.tool], &bins, &hold, &piece, m.t[j].e, tools[a.tool].0, tools[a.tool].1) as i8
                }).collect();
                out.asked[*q] = if vs.is_empty() { "no surface there" } else if vs.contains(&1) { "reached" } else if vs.iter().all(|v| *v == -1) { "blocked" } else { "undecided" }.into();
                continue;
            }
            todo[a.tool].entry(((p.x / tile).floor() as i32, (p.y / tile).floor() as i32)).or_default().push((u32::MAX - *q as u32, [p; 3], 0.0));
        }
        for (i, todo) in todo.iter().enumerate() {
            let r = tools[i].0 * 0.5;
            let tiles: Vec<_> = todo.iter().collect();
            out.tiles += tiles.len();
            let got: Vec<Vec<(u32, Area, i8)>> = tiles.par_iter().map(|(_, ps)| {
                // Just the ground the pieces cover, and the tool round them.
                let (mut l, mut u) = (V::new(1e9, 1e9, 0.0), V::new(-1e9, -1e9, 0.0));
                for (_, p, _) in ps.iter() { for q in p { l = l.min(*q); u = u.max(*q); } }
                let c0 = Instant::now();
                let pad = 2.0 * r + 0.3 + 4.0 * fine;
                let n = |a: f64, b: f64| ((b - a + 2.0 * pad) / fine).ceil() as usize;
                let w = Win { ox: l.x - pad, oy: l.y - pad, w: n(l.x, u.x), h: n(l.y, u.y), s: fine };
                let (hx, hy) = (w.ox + w.w as f64 * fine, w.oy + w.h as f64 * fine);
                let list: Vec<u32> = (0..d.tri.len() as u32).filter(|&j| {
                    let p = &d.tri[j as usize];
                    d.up[j as usize] >= -(m.t[j as usize].h.sin() + 1e-3)
                        && p[0].x.max(p[1].x).max(p[2].x) >= w.ox && p[0].x.min(p[1].x).min(p[2].x) < hx
                        && p[0].y.max(p[1].y).max(p[2].y) >= w.oy && p[0].y.min(p[1].y).min(p[2].y) < hy
                }).collect();
                let (mut top, mut bot) = (Grid::new(w.w, w.h, LOW), Grid::new(w.w, w.h, LOW));
                raster(&d, &list, &w, 0..w.h, &mut top.d, &mut bot.d);
                let c1 = Instant::now();
                let map = Map::of(w, m.e, &top, &bot, &hold, tools[i].0, tools[i].1);
                let c2 = Instant::now();
                let got = ps.iter().map(|&(j, p, ar)| {
                    if j as usize >= m.t.len() {
                        return (j, Area::default(), map.judge(&p, 0.0));
                    }
                    let mut a = Area::default();
                    let mut open = 0.0;
                    map.settle(p, ar, m.t[j as usize].e, 2.0 * fine, &mut a, &mut |_, ar| open += ar);
                    a.open = open;
                    (j, a, 0)
                }).collect();
                for (c, v) in CLK.iter().zip([c1 - c0, c2 - c1, c2.elapsed()]) { c.fetch_add(v.as_micros() as u64, std::sync::atomic::Ordering::Relaxed); }
                CELLS.fetch_add((w.w * w.h) as u64, std::sync::atomic::Ordering::Relaxed);
                got
            }).collect();
            for (j, a, v) in got.into_iter().flatten() {
                if j as usize >= m.t.len() {
                    let q = (u32::MAX - j) as usize;
                    // A face pointing away is blocked.
                    let p = turn(k, asks[q].at);
                    let on: Vec<usize> = (0..d.tri.len()).filter(|&j| (near(p, &d.tri[j]) - p).length() < 0.02).collect();
                    let down = !on.is_empty() && on.iter().all(|&j| d.up[j] < -(m.t[j].h.sin() + 1e-6));
                    out.asked[q] = if on.is_empty() { "no surface there" } else if down { "blocked" } else { match v { 1 => "reached", -1 => "blocked", _ => "undecided" } }.into();
                    continue;
                }
                let j = j as usize;
                let o = &mut out.area[k][i];
                o.reached += a.reached; o.blocked += a.blocked; o.open += a.open;
                by[i][m.t[j].face as usize] += a.open;
                // Why it is open: a wall, a curved face, or a floor or slope.
                out.why[if d.up[j].abs() < 0.17 { 0 } else if m.t[j].h > 0.1 { 1 } else { 2 }] += a.open;
            }
            if fine > 0.0 { for (f, a) in by[i].iter().enumerate() { if *a > 0.0 { out.open_faces.push((*a, f as u32, k, i)); } } }
        }
        out.times.fine += t0.elapsed().as_secs_f64();
    }
    out.open_faces.sort_by(|a, b| b.0.total_cmp(&a.0));
    out
}
use crate::thick::near;
