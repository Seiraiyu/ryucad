// Method A: opposed points on the certified mesh. Throwaway (ryumfg 0.B).
use ryukei::geom::{Curve, Point3, Surface, Vector3 as V};
use ryukei::mesh::{BodyMesh, MeshParams, tessellate};
use ryukei::topo::{Body, FaceId};
use rayon::prelude::*;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

pub const TINY: f64 = 2e-8;
/// A wall is clear when it is surely no thinner than this much under the
/// limit: walls drawn at the limit are common, and a bound on a curved one
/// never reaches it.
pub fn slack(t: f64) -> f64 { static S: std::sync::OnceLock<f64> = std::sync::OnceLock::new(); (t * *S.get_or_init(|| std::env::var("SLACK").map_or(1e-2, |v| v.parse().unwrap()))).max(TINY) }

/// The line between opposed points is within 30 degrees of both normals
/// (a ball touching both leaves at most 10): the cosine.
pub const SQUARE: f64 = 0.866_025_403_784_438_6;
/// 25 degrees' cosine: past it a line surely isn't square enough to be thin.
pub const SQUARER: f64 = 0.906_307_787_036_65;
pub const EASE: f64 = 5.0 * core::f64::consts::PI / 180.0;

/// A point known within `pe`, and its outward normal within `ne` radians.
#[derive(Clone, Copy)]
pub struct Pt { pub p: V, pub n: V, pub pe: f64, pub ne: f64 }
/// A piece of a triangle: every surface point it stands for is within `e`
/// of it, with a normal within `h` of `n`.
#[derive(Clone, Copy)]
pub struct Tri { pub v: [Pt; 3], pub n: V, pub h: f64, pub e: f64, pub flat: bool, pub ruled: bool, pub r: f64, pub tol: f64, pub rim: [bool; 3], pub wide: f64, pub k: f64, pub s: u32 }

pub fn unit(v: V) -> V { v * (1.0 / v.length()) }
/// The angle between unit vectors.
pub fn ang(a: V, b: V) -> f64 { 2.0 * ryukei::math::asin(((a - b).length() * 0.5).min(1.0)) }
pub fn cosh2(a: f64) -> f64 { ryukei::math::cos(a.clamp(0.0, 3.1) * 0.5) }

/// The nearest point of triangle `t` to `p` (Ericson).
pub fn near(p: V, t: &[V; 3]) -> V {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 { return a; }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 { return b; }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 { return a + ab * (d1 / (d1 - d3)); }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 { return c; }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 { return a + ac * (d2 / (d2 - d6)); }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let d = va + vb + vc;
    if d == 0.0 { return a; }
    a + ab * (vb / d) + ac * (vc / d)
}
fn seg_seg(p1: V, q1: V, p2: V, q2: V) -> f64 {
    let (d1, d2, r) = (q1 - p1, q2 - p2, p1 - p2);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    if a <= 1e-30 || e <= 1e-30 { return r.length().min((q1 - p2).length()).min((p1 - q2).length()); }
    let (c, b) = (d1.dot(r), d1.dot(d2));
    let den = a * e - b * b;
    let mut s = if den > 1e-14 * a * e { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
    let mut t = (b * s + f) / e;
    if t < 0.0 { t = 0.0; s = (-c / a).clamp(0.0, 1.0); }
    else if t > 1.0 { t = 1.0; s = ((b - c) / a).clamp(0.0, 1.0); }
    (p1 + d1 * s - p2 - d2 * t).length()
}
fn seg_hits(p: V, q: V, t: &[V; 3]) -> bool {
    let n = (t[1] - t[0]).cross(t[2] - t[0]);
    let (a, b) = (n.dot(p - t[0]), n.dot(q - t[0]));
    if a * b > 0.0 || a == b { return false; }
    let x = p + (q - p) * (a / (a - b));
    (near(x, t) - x).length() <= 1e-10
}
pub fn pts(t: &Tri) -> [V; 3] { [t.v[0].p, t.v[1].p, t.v[2].p] }
fn tri_tri(a: &[V; 3], b: &[V; 3], cross: bool) -> f64 {
    for i in 0..3 {
        if !cross { break; }
        if seg_hits(a[i], a[(i + 1) % 3], b) || seg_hits(b[i], b[(i + 1) % 3], a) { return 0.0; }
    }
    let mut d = f64::INFINITY;
    for i in 0..3 {
        d = d.min((near(a[i], b) - a[i]).length()).min((near(b[i], a) - b[i]).length());
        for j in 0..3 { d = d.min(seg_seg(a[i], a[(i + 1) % 3], b[j], b[(j + 1) % 3])); }
    }
    d
}

/// The least thickness any opposed points of the two pieces may have.
/// Points surely opposed are thin; points that can't be opposed within 5
/// degrees less are clear. Between the two either answer is right, or the
/// line where surfaces stop being opposed would never be settled.
fn low(a: &Tri, b: &Tri, opp: f64, t: f64) -> f64 {
    let phi = ang(a.n, -b.n) - a.h - b.h;
    if phi > opp - EASE { return f64::INFINITY; }
    let (pa, pb) = (pts(a), pts(b));
    // The line must start into the material at both ends.
    let into = |s: &Tri, ps: &[V; 3], o: &Tri, po: &[V; 3], opposed: f64| {
        let (mut lo, mut hi, mut far) = (f64::INFINITY, f64::NEG_INFINITY, 0.0f64);
        for q in po { for p in ps {
            let d = -s.n.dot(*q - *p);
            lo = lo.min(d); hi = hi.max(d); far = far.max((*q - *p).length());
        } }
        // A plane's corners are on it, but for an edge looser than the default.
        let off = |t: &Tri| if t.tol > 1e-8 { t.tol } else { TINY * 0.25 };
        let e = if s.flat { off(s) } else { s.e } + if o.flat && opposed < 1e-9 { off(o) } else { o.e };
        let w = far * s.h.min(1.0) + e;
        (lo - w, hi + w)
    };
    let opposed = ang(a.n, -b.n);
    let (la, ha) = into(a, &pa, b, &pb, opposed);
    let (lb, hb) = into(b, &pb, a, &pa, opposed);
    // Two faces in one plane, back to back, have no wall between them.
    if ha.min(hb) <= 1e-7 { return f64::INFINITY; }
    // Cheap bounds first: the boxes', and the depth along either normal.
    let c = cosh2(phi.max(0.0));
    let bx = |p: &[V; 3]| (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]));
    let ((l0, h0), (l1, h1)) = (bx(&pa), bx(&pb));
    let far = ((l1 - h0).max(l0 - h1).max(V::new(0.0, 0.0, 0.0)).length() - a.e - b.e).max(la).max(lb);
    if far >= t * c { return far / c; }
    let gap = (tri_tri(&pa, &pb, la <= 0.0 && lb <= 0.0) - a.e - b.e).max(0.0);
    if ha.min(hb) < gap * SQUARER { return f64::INFINITY; }
    let d = gap.max(la).max(lb).max(0.0);
    d / cosh2(phi.max(0.0))
}
/// The thickness at a pair of true points, if they are surely opposed.
fn witness(a: &Pt, b: &Pt, opp: f64) -> Option<(f64, V, V)> {
    let d = b.p - a.p;
    let l = d.length();
    let phi = ang(a.n, -b.n) + a.ne + b.ne;
    if phi > opp || l < 1e-9 { return None; }
    let pe = a.pe + b.pe;
    if -a.n.dot(d) - pe - l * a.ne <= l * SQUARE || b.n.dot(d) - pe - l * b.ne <= l * SQUARE { return None; }
    Some(((l + pe) / cosh2(phi), a.p, b.p))
}
fn at(t: &Tri, p: V) -> Pt {
    if t.flat { Pt { p, n: t.n, pe: t.tol, ne: 0.0 } } else { Pt { p, n: t.n, pe: t.e, ne: t.h } }
}
fn witnesses(a: &Tri, b: &Tri, opp: f64) -> Option<(f64, V, V)> {
    let mut best: Option<(f64, V, V)> = None;
    let mut take = |w: Option<(f64, V, V)>| if let Some(w) = w && best.is_none_or(|b| w.0 < b.0) { best = Some(w) };
    let (pa, pb) = (pts(a), pts(b));
    let mid = |t: &[V; 3]| (t[0] + t[1] + t[2]) * (1.0 / 3.0);
    take(witness(&at(a, mid(&pa)), &at(b, near(mid(&pa), &pb)), opp));
    take(witness(&at(b, mid(&pb)), &at(a, near(mid(&pb), &pa)), opp).map(|w| (w.0, w.2, w.1)));
    for i in 0..3 {
        take(witness(&a.v[i], &at(b, near(pa[i], &pb)), opp));
        take(witness(&b.v[i], &at(a, near(pb[i], &pa)), opp).map(|w| (w.0, w.2, w.1)));
        if !(a.flat && b.flat) { for j in 0..3 { take(witness(&a.v[i], &b.v[j], opp)); } }
    }
    best
}
fn longest(t: &Tri) -> (usize, f64) {
    let p = pts(t);
    let mut m = (0, 0.0);
    for i in 0..3 { let l = (p[(i + 1) % 3] - p[i]).length(); if l > m.1 { m = (i, l); } }
    m
}
/// How far a cylinder's piece may be from its triangle: its own turn's sag.
fn sag(t: &Tri) -> f64 { if t.k > 0.0 { t.e - t.tol } else { t.r * t.h * t.h * 0.5 } }
/// The most a surface of this kind bends near these points, per metre;
/// zero where the probe doesn't know.
fn bend(s: &Surface, v: &[Pt; 3]) -> f64 {
    match s {
        Surface::Sphere(s) => 1.0 / s.radius(),
        Surface::Torus(t) if t.major() > t.minor() * 1.01 => (1.0 / t.minor()).max(1.0 / (t.major() - t.minor())),
        Surface::Cone(c) => {
            let f = s.frame().unwrap();
            let _ = c;
            let (o, z) = (v3(f.origin()), f.z().get());
            let l = v.iter().map(|p| { let d = p.p - o; (d - z * d.dot(z)).length() }).fold(f64::INFINITY, f64::min);
            let w = (0..3).map(|i| (v[i].p - v[(i + 1) % 3].p).length()).fold(0.0, f64::max);
            // Across a wide triangle the axis may be nearer than its corners.
            let least = l - w * w / l.max(1e-9);
            if least > 0.25 * l { 1.0 / least } else { 0.0 }
        }
        _ => 0.0,
    }
}
fn split(t: &Tri, turn: bool, on: &[Surface]) -> [Tri; 2] {
    let mut i = longest(t).0;
    if turn && t.r > 0.0 {
        let w = [0, 1, 2].map(|i| ang(t.v[i].n, t.v[(i + 1) % 3].n));
        i = if w[0] >= w[1] && w[0] >= w[2] { 0 } else if w[1] >= w[2] { 1 } else { 2 };
    }
    let (a, b, c) = (t.v[i], t.v[(i + 1) % 3], t.v[(i + 2) % 3]);
    let mut m = at(t, (a.p + b.p) * 0.5);
    let rims = [[t.rim[i], false, t.rim[(i + 2) % 3]], [t.rim[i], t.rim[(i + 1) % 3], false]];
    if t.flat {
        let of = |v, rim: [bool; 3]| Tri { v, rim, e: if rim.contains(&true) { t.wide } else { t.tol }, ..*t };
        return [of([a, m, c], rims[0]), of([m, b, c], rims[1])];
    }
    if t.k > 0.0 {
        // On the surface itself: the pieces are the surface over the flat
        // halves, and turn and sag no more than its greatest bend allows.
        let s = &on[t.s as usize];
        let q = s.project(Point3::new(m.p.x, m.p.y, m.p.z));
        if let Some(n) = s.normal(q.param.0, q.param.1) {
            let n = n.get();
            m = Pt { p: v3(q.point), n: if n.dot(t.n) >= 0.0 { n } else { -n }, pe: 1e-10, ne: 1e-10 };
            return [[a, m, c], [m, b, c]].map(|v| {
                let n = unit(v[0].n + v[1].n + v[2].n);
                let w = (0..3).map(|i| (v[i].p - v[(i + 1) % 3].p).length()).fold(0.0, f64::max);
                Tri { v, n, h: (1.1 * t.k * w + 1e-9).min(t.h), e: (0.6 * t.k * w * w + t.tol).min(t.e), ..*t }
            });
        }
    }
    if !t.ruled { return [Tri { v: [a, m, c], ..*t }, Tri { v: [m, b, c], ..*t }]; }
    // Round a cylinder or a cone the normal turns with the parameter, so
    // the middle's is the bisector (a cone's to second order).
    let w = ang(a.n, b.n);
    m.n = unit(a.n + b.n);
    m.ne = if t.r > 0.0 { 1e-12 } else { w * w + 1e-12 };
    if t.r > 0.0 {
        // On the cylinder itself.
        let out = if (b.p - a.p).dot(b.n - a.n) >= 0.0 { 1.0 } else { -1.0 };
        m.p = m.p + m.n * (out * t.r * (1.0 - ryukei::math::cos(w * 0.5)));
        m.pe = a.pe.max(b.pe) + 1e-10;
    }
    [[a, m, c], [m, b, c]].map(|v| {
        let n = unit(v[0].n + v[1].n + v[2].n);
        let h = v.iter().map(|x| ang(x.n, n)).fold(0.0, f64::max);
        let mut k = Tri { v, n, h: (h * (1.0 + h) + 1e-12).min(t.h), ..*t };
        if t.r > 0.0 { k.e = k.e.min(sag(&k) + t.tol); }
        k
    })
}

struct Item { lo: f64, hi: f64, seq: u32, a: Tri, b: Tri }
impl PartialEq for Item { fn eq(&self, o: &Self) -> bool { self.cmp(o) == Ordering::Equal } }
impl Eq for Item {}
impl PartialOrd for Item { fn partial_cmp(&self, o: &Self) -> Option<Ordering> { Some(self.cmp(o)) } }
impl Ord for Item { fn cmp(&self, o: &Self) -> Ordering { o.lo.total_cmp(&self.lo).then(o.seq.cmp(&self.seq)) } }

/// A mesh's triangles with bounds, and a tree over them.
pub struct Mesh { pub tris: Vec<Tri>, pub face: Vec<u32>, pub pos: Vec<[u32; 3]>, nodes: Vec<Node>, order: Vec<u32>, pub faults: Vec<FaceId>, pub faces: Vec<FaceId>, pub on: Vec<Surface> }
struct Node { lo: V, hi: V, n: V, h: f64, e: f64, from: u32, to: u32, kids: Option<[u32; 2]> }

pub fn face_tol(body: &Body, f: FaceId) -> f64 {
    let mut t = 1e-8f64;
    for l in body.face_loops(f) { for fin in body.loop_fins(l) {
        let e = body.edge(body.fin(fin).unwrap().edge).unwrap();
        t = t.max(e.tolerance.get());
        for v in [e.start, e.end] { t = t.max(body.vertex(v).unwrap().tolerance.get()); }
    } }
    t
}
fn v3(p: Point3) -> V { p - Point3::new(0.0, 0.0, 0.0) }

impl Mesh {
    pub fn of(body: &Body, chord: f64, angle: f64) -> Mesh {
        let params = MeshParams { max_triangles: 8_000_000, ..MeshParams::new(chord, angle) };
        let m: BodyMesh = tessellate(body, &params).unwrap();
        let faces: Vec<FaceId> = body.faces().collect();
        // Where a curved edge bounds a plane, the triangles' straight side
        // leaves a sliver a chord wide; elsewhere a plane has no error.
        let bent: BTreeSet<u32> = m.edges.iter().filter(|e| !matches!(body.curve(body.edge(e.edge).unwrap().curve).unwrap(), Curve::Line(_)))
            .flat_map(|e| e.positions.iter().copied()).collect();
        let (mut tris, mut face, mut pos) = (vec![], vec![], vec![]);
        for fm in &m.faces {
            let k = faces.iter().position(|f| *f == fm.face).unwrap() as u32;
            let s = body.surface(body.face(fm.face).unwrap().surface).unwrap();
            let flat = matches!(s, Surface::Plane(_));
            let ruled = matches!(s, Surface::Cylinder(_) | Surface::Cone(_));
            let tol = face_tol(body, fm.face);
            let r = if let Surface::Cylinder(c) = s { c.radius() } else { 0.0 };
            for t in &m.triangles[fm.triangles.start as usize..fm.triangles.end as usize] {
                let c = t.map(|i| m.corners[i as usize]);
                let v = c.map(|c| Pt { p: v3(m.positions[c.position as usize]), n: c.normal.get(), pe: tol, ne: 1e-12 });
                let n = unit(v[0].n + v[1].n + v[2].n);
                let spread = v.iter().map(|x| ang(x.n, n)).fold(0.0, f64::max);
                let h = if flat { 1e-12 } else if ruled { spread + 1e-12 } else { angle };
                let rim = [0, 1, 2].map(|i| bent.contains(&c[i].position) && bent.contains(&c[(i + 1) % 3].position));
                tris.push(Tri { v, n, h, e: if flat && !rim.contains(&true) { tol } else { chord + tol }, flat, ruled, r, tol, rim, wide: chord + tol, k: bend(s, &v), s: k });
                let last: &mut Tri = tris.last_mut().unwrap();
                if r > 0.0 { last.e = last.e.min(sag(last) + tol); }
                face.push(k);
                pos.push(c.map(|c| c.position));
            }
        }
        let mut out = Mesh { tris, face, pos, nodes: vec![], order: vec![], faults: m.faults.iter().map(|x| x.face).collect(), on: faces.iter().map(|&f| body.surface(body.face(f).unwrap().surface).unwrap().clone()).collect(), faces };
        out.order = (0..out.tris.len() as u32).collect();
        if !out.tris.is_empty() { out.build(0, out.tris.len()); }
        out
    }
    fn build(&mut self, from: usize, to: usize) -> u32 {
        let (mut lo, mut hi) = (V::new(1e9, 1e9, 1e9), V::new(-1e9, -1e9, -1e9));
        let (mut n, mut e) = (V::new(0.0, 0.0, 0.0), 0.0f64);
        for &i in &self.order[from..to] {
            let t = &self.tris[i as usize];
            for p in pts(t) { lo = lo.min(p); hi = hi.max(p); }
            n = n + t.n; e = e.max(t.e);
        }
        let n = if n.length() > 1e-9 { unit(n) } else { V::new(0.0, 0.0, 1.0) };
        let h = self.order[from..to].iter().map(|&i| { let t = &self.tris[i as usize]; ang(t.n, n) + t.h }).fold(0.0, f64::max);
        let me = self.nodes.len();
        self.nodes.push(Node { lo, hi, n, h, e, from: from as u32, to: to as u32, kids: None });
        if to - from > 4 {
            // By normal first while the cone is wide, else by position.
            let d = hi - lo;
            let axis = if d.x >= d.y && d.x >= d.z { V::new(1.0, 0.0, 0.0) } else if d.y >= d.z { V::new(0.0, 1.0, 0.0) } else { V::new(0.0, 0.0, 1.0) };
            let tris = &self.tris;
            let key = |i: u32| { let p = pts(&tris[i as usize]); (p[0] + p[1] + p[2]).dot(axis) };
            self.order[from..to].sort_by(|&a, &b| key(a).total_cmp(&key(b)).then(a.cmp(&b)));
            let mid = (from + to) / 2;
            let l = self.build(from, mid);
            let r = self.build(mid, to);
            self.nodes[me].kids = Some([l, r]);
        }
        me as u32
    }
    /// Triangles that may be opposed to `a` within `t`.
    fn around(&self, a: &Tri, t: f64, opp: f64) -> Vec<u32> {
        let mut out = vec![];
        if self.nodes.is_empty() { return out; }
        let pa = pts(a);
        let (alo, ahi) = (pa[0].min(pa[1]).min(pa[2]), pa[0].max(pa[1]).max(pa[2]));
        let mut stack = vec![0u32];
        while let Some(i) = stack.pop() {
            let n = &self.nodes[i as usize];
            let gap = (n.lo - ahi).max(alo - n.hi).max(V::new(0.0, 0.0, 0.0)).length();
            if gap - a.e - n.e >= t || ang(-a.n, n.n) - a.h - n.h > opp { continue; }
            match n.kids {
                Some([l, r]) => { stack.push(l); stack.push(r); }
                None => out.extend(&self.order[n.from as usize..n.to as usize]),
            }
        }
        out.sort_unstable();
        out
    }
}

/// What the search says of one triangle at one limit.
#[derive(Clone, Copy)]
pub struct Verdict { pub lo: f64, pub hi: f64, pub at: Option<(V, V)>, pub with: u32, pub evals: u32, pub open: f64 }
impl Verdict {
    pub fn thin(&self, t: f64) -> bool { self.hi < t - TINY }
    pub fn open(&self, t: f64) -> bool { !self.thin(t) && self.lo < t - slack(t) }
}
/// The least thickness at triangle `i`, as far as it matters below `t`.
fn judge(m: &Mesh, i: usize, t: f64, opp: f64, cap: u32) -> Verdict {
    let a = m.tris[i];
    let mut out = Verdict { lo: t, hi: f64::INFINITY, at: None, with: 0, evals: 0, open: 0.0 };
    let near = m.around(&a, t, opp);
    // Each partner's own best-first search, sharing the best so far.
    let mut heap = BinaryHeap::new();
    let mut seq = 0u32;
    let mut owner = vec![];
    let mut push = |heap: &mut BinaryHeap<Item>, owner: &mut Vec<u32>, a: Tri, b: Tri, j: u32, out: &mut Verdict| {
        out.evals += 1;
        let phi = ang(a.n, -b.n) - a.h - b.h;
        if phi > opp { return; }
        let lo = low(&a, &b, opp, t);
        if lo >= t - slack(t) && phi <= opp - EASE { return; }
        let mut hi = f64::INFINITY;
        if let Some(w) = witnesses(&a, &b, opp) { hi = w.0; if w.0 < out.hi { out.hi = w.0; out.at = Some((w.1, w.2)); out.with = j; } }
        if lo >= t - slack(t) { return; }
        heap.push(Item { lo, hi, seq, a, b });
        owner.push(j);
        seq += 1;
    };
    for &j in &near { push(&mut heap, &mut owner, a, m.tris[j as usize], j, &mut out); }
    let mut floor = f64::INFINITY; // the least bound of what is left at the floor
    while let Some(x) = heap.pop() {
        if x.lo >= if out.hi < t - TINY { out.hi - (out.hi * 0.02).max(5e-7) } else { t - slack(t) } { floor = floor.min(x.lo); break; }
        // Thin already: a little more to sharpen the value, no more.
        if out.hi < t - TINY && out.evals > near.len() as u32 + 60 { floor = floor.min(x.lo); break; }
        // A knife edge: thinner than a fiftieth of the limit is thin enough.
        if out.hi < t * 0.02 { floor = floor.min(x.lo); break; }
        let (la, lb) = (longest(&x.a).1, longest(&x.b).1);
        let e = 2.5 * (x.a.e + x.b.e);
        let open = |out: &mut Verdict, i: &Item| out.open += area(&i.a);
        // Its own error leaves nothing for a split to settle: a finer mesh may.
        let (sa, sb) = (sag(&x.a), sag(&x.b));
        let turn = sa.max(sb) > slack(t) * 0.25;
        if !turn && !(x.a.flat && x.b.flat) && (x.hi - x.lo <= e || la.max(lb) < e.min(t / 64.0)) { floor = floor.min(x.lo); open(&mut out, &x); continue; }
        if (la.max(lb) < t / 64.0 || out.evals >= cap) && std::env::var("WHY").is_ok() {
            let j = owner[x.seq as usize] as usize;
            eprintln!("tri {i} face {} e {:.4} h {:.3} with {j} face {} e {:.4} h {:.3} lo {:.4} hi {:.4} best {:.4} near {} evals {} phi {:.2} left {} ea {:.3} eb {:.3} pieces {:?} {:?}", m.face[i], a.e*1e3, a.h, m.face[j], m.tris[j].e*1e3, m.tris[j].h, x.lo*1e3, x.hi*1e3, out.hi*1e3, near.len(), out.evals, ang(a.n, -m.tris[j].n).to_degrees(), heap.len(), la*1e3, lb*1e3, pts(&x.a).map(|p| [p.x*1e3,p.y*1e3,p.z*1e3]), pts(&x.b).map(|p| [p.x*1e3,p.y*1e3,p.z*1e3]));
        }
        if la.max(lb) < t / 64.0 || out.evals >= cap { floor = floor.min(x.lo); open(&mut out, &x); if out.evals >= cap { for y in heap.drain() { open(&mut out, &y); } break; } continue; }
        let j = owner[x.seq as usize];
        if if turn { sa >= sb } else { la >= lb } { for s in split(&x.a, turn, &m.on) { push(&mut heap, &mut owner, s, x.b, j, &mut out); } }
        else { for s in split(&x.b, turn, &m.on) { push(&mut heap, &mut owner, x.a, s, j, &mut out); } }
    }
    out.lo = floor.min(t);
    out.open = out.open.min(area(&a));
    out
}

pub struct Place { pub lo: f64, pub hi: f64, pub at: (V, V), pub faces: BTreeSet<u32>, pub area: f64, pub inside: String, tried: Vec<(f64, (V, V))> }
pub struct Report { pub places: Vec<Place>, pub area: f64, pub open: f64, pub thin: f64, pub tris: usize, pub rounds: usize, pub faults: usize, pub evals: u64, pub capped: usize, pub open_faces: BTreeMap<String, f64>, pub mesh_s: f64, pub confirm_s: f64 }
pub fn area(t: &Tri) -> f64 { let p = pts(t); (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5 }
fn kind(body: &Body, f: FaceId) -> &'static str {
    match body.surface(body.face(f).unwrap().surface).unwrap() {
        Surface::Plane(_) => "plane", Surface::Cylinder(_) => "cylinder", Surface::Cone(_) => "cone",
        Surface::Sphere(_) => "sphere", Surface::Torus(_) => "torus", _ => "general",
    }
}

pub fn run(body: &Body, t: f64, opp: f64) -> Report {
    let cap: u32 = std::env::var("CAP").map_or(1_000, |c| c.parse().unwrap());
    let size = {
        let (mut lo, mut hi) = (V::new(1e9, 1e9, 1e9), V::new(-1e9, -1e9, -1e9));
        for v in body.vertices() { let p = v3(body.vertex(v).unwrap().point); lo = lo.min(p); hi = hi.max(p); }
        (hi - lo).length()
    };
    let foot = t / 32.0;
    let mut chord = (size * 1e-3).min(t / 8.0).max(foot);
    let mut rounds = 0;
    let mut clear: BTreeSet<u32> = BTreeSet::new(); // faces already surely clear
    let mut mesh_s = 0.0;
    loop {
        rounds += 1;
        let s = std::time::Instant::now();
        let m = Mesh::of(body, chord, 0.2);
        mesh_s += s.elapsed().as_secs_f64();
        let v: Vec<Verdict> = (0..m.tris.len()).into_par_iter().map(|i| {
            if clear.contains(&m.face[i]) { return Verdict { lo: t, hi: f64::INFINITY, at: None, with: 0, evals: 0, open: 0.0 }; }
            judge(&m, i, t, opp, if chord > foot { 500 } else { cap })
        }).collect();
        if v.iter().any(|x| x.open(t)) && chord > foot {
            let hot: BTreeSet<u32> = (0..v.len()).filter(|&i| v[i].hi < t || v[i].lo < t - slack(t)).map(|i| m.face[i]).collect();
            clear = m.face.iter().copied().filter(|f| !hot.contains(f)).collect();
            chord = (chord / 4.0).max(foot);
            continue;
        }
        // Thin triangles that touch, or face each other, are one place.
        let mut up: Vec<usize> = (0..v.len()).collect();
        fn root(up: &mut [usize], mut i: usize) -> usize { while up[i] != i { up[i] = up[up[i]]; i = up[i]; } i }
        let mut by: BTreeMap<u32, usize> = BTreeMap::new();
        for i in 0..v.len() { if v[i].thin(t) {
            for p in m.pos[i] { let j = *by.entry(p).or_insert(i); let (a, b) = (root(&mut up, i), root(&mut up, j)); up[a.max(b)] = a.min(b); }
            let j = v[i].with as usize;
            if v[j].thin(t) { let (a, b) = (root(&mut up, i), root(&mut up, j)); up[a.max(b)] = a.min(b); }
        } }
        let mut places: BTreeMap<usize, Place> = BTreeMap::new();
        let (mut all, mut open, mut thin) = (0.0, 0.0, 0.0);
        let mut open_faces = BTreeMap::new();
        for i in 0..v.len() {
            let a = area(&m.tris[i]);
            all += a;
            if v[i].open(t) && std::env::var("OPEN").is_ok() {
                let j = v[i].with as usize;
                eprintln!("open area {:.4} face {}-{} e {:.4} lo {:.5} hi {:.5} with {}-{} at {:?}", a * 1e6, m.face[i], kind(body, m.faces[m.face[i] as usize]), m.tris[i].e * 1e3, v[i].lo * 1e3, v[i].hi * 1e3, m.face[j], kind(body, m.faces[m.face[j] as usize]), v[i].at.map(|x| [x.0.x, x.0.y, x.0.z, x.1.x, x.1.y, x.1.z].map(|c| (c * 1e6).round() / 1e3)));
            }
            if v[i].open(t) { let a = v[i].open; open += a; *open_faces.entry(format!("{}-{}", m.face[i], kind(body, m.faces[m.face[i] as usize]))).or_insert(0.0) += a * 1e6; }
            if v[i].thin(t) && std::env::var("THIN").is_ok_and(|f| f == m.face[i].to_string()) {
                let j = v[i].with as usize; let x = v[i].at.unwrap();
                eprintln!("thin area {:.3} lo {:.7} hi {:.7} with {}-{} at {:?} tri {:?}", a * 1e6, v[i].lo * 1e3, v[i].hi * 1e3, m.face[j], kind(body, m.faces[m.face[j] as usize]), [x.0, x.1].map(|p| [p.x * 1e3, p.y * 1e3, p.z * 1e3]), pts(&m.tris[i]).map(|p| [p.x * 1e3, p.y * 1e3, p.z * 1e3]));
            }
            if v[i].thin(t) {
                thin += a;
                let r = root(&mut up, i);
                let p = places.entry(r).or_insert(Place { lo: v[i].lo, hi: f64::INFINITY, at: v[i].at.unwrap(), faces: BTreeSet::new(), area: 0.0, inside: String::new(), tried: vec![] });
                p.tried.push((v[i].hi, v[i].at.unwrap()));
                let (x, y) = (pts(&m.tris[i]), pts(&m.tris[v[i].with as usize]));
                let c = (x[0] + x[1] + x[2]) * (1.0 / 3.0);
                p.tried.push((v[i].hi, (c, near(c, &y))));
                p.lo = p.lo.min(v[i].lo); p.area += a; p.faces.insert(m.face[i]);
                if v[i].hi < p.hi { p.hi = v[i].hi; p.at = v[i].at.unwrap(); }
            }
        }
        let mut places: Vec<Place> = places.into_values().collect();
        let s0 = std::time::Instant::now();
        // One pair of the place with its midpoint surely inside the body.
        places.par_iter_mut().for_each(|p| {
            p.tried.sort_by(|a, b| a.0.total_cmp(&b.0));
            let step = p.tried.len().div_ceil(16);
            let look = |at: (V, V)| {
                let c = (at.0 + at.1) * 0.5;
                match ryukei::intersect::point_in_body(body, Point3::new(c.x, c.y, c.z)) { Ok(x) => format!("{x:?}"), Err(_) => "Unknown".into() }
            };
            for (_, at) in p.tried.iter().step_by(step) {
                p.inside = look(*at);
                if p.inside == "Inside" { break; }
            }
        });
        places.sort_by(|a, b| a.hi.total_cmp(&b.hi));
        return Report { places, area: all, open, thin, tris: m.tris.len(), rounds, faults: m.faults.len(), evals: v.iter().map(|x| x.evals as u64).sum(), capped: v.iter().filter(|x| x.evals >= cap).count(), open_faces, mesh_s, confirm_s: s0.elapsed().as_secs_f64() };
    }
}
