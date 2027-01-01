
#[cfg(test)]
mod rv {
    #![allow(warnings, clippy::all)]
    use super::*;
    use crate::geom::{Cone, Cylinder, Frame, Plane, Sphere, Torus};
    struct G(u64);
    impl G {
        fn n(&mut self) -> f64 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (self.0 >> 11) as f64 / (1u64 << 53) as f64 }
        fn u(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.n() }
        fn l(&mut self, a: f64, b: f64) -> f64 { self.u(a.ln(), b.ln()).exp() }
        fn k(&mut self, n: usize) -> usize { ((self.n() * n as f64) as usize).min(n - 1) }
        fn v(&mut self) -> Vector3 { loop { let v = Vector3::new(self.u(-1., 1.), self.u(-1., 1.), self.u(-1., 1.)); let l = v.length(); if l > 0.1 && l < 1. { return v * (1. / l); } } }
    }
    #[derive(Clone, Copy, Debug)]
    enum K { Plane, Cyl(f64), Sph(f64), Tor(f64, f64), Cone(f64, f64) }
    /// A surface through `p` with normal `n` there, and its signed distance.
    fn through(g: &mut G, p: Point3, n: Vector3, scale: f64) -> Option<(K, Surface, Box<dyn Fn(Point3) -> f64>)> {
        let flip = if g.k(2) == 0 { 1. } else { -1. };
        let n = n * flip;
        let t = { let t = n.cross(g.v()); t * (1. / t.length()) };
        let b = n.cross(t);
        let r = scale * g.l(0.02, 30.);
        let k = match g.k(6) { 0 => K::Plane, 1 => K::Cyl(r), 2 => K::Sph(r), 3 => K::Tor(r, r * g.u(0.05, 0.98)), _ => K::Cone(r, if g.k(3) == 0 { g.l(0.001, 0.1) } else { g.u(0.05, 1.5) }) };
        // local point, local normal (n), local tangent
        let th = g.u(0., 6.283);
        let (o, z, s): (Point3, Vector3, Surface);
        match k {
            K::Plane => { o = p; z = n; s = Surface::Plane(Plane::new(Frame::new(o, z, t).ok()?)); }
            K::Cyl(r) => { o = p - n * r; z = t; s = Surface::Cylinder(Cylinder::new(Frame::new(o, z, n).ok()?, r).ok()?); }
            K::Sph(r) => { o = p - n * r; z = t; s = Surface::Sphere(Sphere::new(Frame::new(o, z, n).ok()?, r).ok()?); }
            K::Tor(a, c) => {
                // normal = cos w * radial + sin w * z; near w = pi the inner side, near pi/2 the top
                let w = g.u(0., 6.283); let (sw, cw) = w.sin_cos();
                // radial e and axis z in the plane of n and b
                let e = n * cw - b * sw; z = n * sw + b * cw;
                o = p - e * (a + c * cw) - z * (c * sw);
                s = Surface::Torus(Torus::new(Frame::new(o, z, e).ok()?, a, c).ok()?);
            }
            K::Cone(r, h) => {
                let (sh, ch) = h.sin_cos();
                let e = n * ch + b * sh; z = b * ch - n * sh;
                o = p - e * r;
                // how far along, so p may be near the apex
                let q = r * if g.k(2) == 0 { g.l(1e-4, 1.) } else { g.u(0.5, 2.) };
                let o2 = p - e * q - z * ((q - r) / h.tan());
                let f = Frame::new(o2, z, e).ok()?;
                let sf = Surface::Cone(Cone::new(f, r, h).ok()?);
                let (fz, _) = (z, ());
                return Some((k, sf, Box::new(move |p: Point3| { let d = p - o2; let v = d.dot(fz); let q = (d - fz * v).length(); q * ch - r * ch - v * sh })));
            }
        }
        let f: Box<dyn Fn(Point3) -> f64> = match k {
            K::Plane => Box::new(move |p| (p - o).dot(z)),
            K::Cyl(r) => Box::new(move |p| { let d = p - o; (d - z * d.dot(z)).length() - r }),
            K::Sph(r) => Box::new(move |p| (p - o).length() - r),
            K::Tor(a, c) => Box::new(move |p| { let d = p - o; let v = d.dot(z); ((d - z * v).length() - a).hypot(v) - c }),
            _ => unreachable!(),
        };
        Some((k, s, f))
    }
    fn root(fs: &[&Box<dyn Fn(Point3) -> f64>; 3], mut p: Point3, small: f64) -> Option<Point3> {
        for _ in 0..60 {
            let f = [fs[0](p), fs[1](p), fs[2](p)];
            let h = 1e-5 * small;
            let gr = [0, 1, 2].map(|i| { let c = |v: Vector3| (fs[i](p + v) - fs[i](p - v)) / (2. * h); Vector3::new(c(Vector3::new(h, 0., 0.)), c(Vector3::new(0., h, 0.)), c(Vector3::new(0., 0., h))) });
            let det = gr[0].dot(gr[1].cross(gr[2]));
            if !(det.abs() > 1e-13) { return None; }
            let st = (gr[1].cross(gr[2]) * f[0] + gr[2].cross(gr[0]) * f[1] + gr[0].cross(gr[1]) * f[2]) * (1. / det);
            let l = st.length();
            if !l.is_finite() { return None; }
            let st = if l > 0.3 * small { st * (0.3 * small / l) } else { st };
            p = p - st;
            if l < 1e-13 * small { break; }
        }
        (0..3).all(|i| fs[i](p).abs() < 1e-11 * small).then_some(p)
    }
    #[test]
    fn rv_two_corners() {
        let from: u64 = std::env::var("FROM").map_or(0, |x| x.parse().unwrap());
        let (mut asked, mut proved, mut pairs, mut near, mut broken) = (0u64, 0u64, 0u64, 0u64, 0u64);
        let mut tight: f64 = f64::INFINITY; let mut kinds = std::collections::BTreeMap::new();
        for seed in from..from + 400_000 {
            let mut g = G(seed.wrapping_mul(0x9E3779B97F4A7C15) + 2760);
            let p = Point3::new(g.u(-0.1, 0.1), g.u(-0.1, 0.1), g.u(-0.1, 0.1));
            let scale = g.l(1e-6, 1.);
            let (n0, n1) = (g.v(), g.v());
            let t = n0.cross(n1);
            if t.length() < 1e-3 { continue; }
            let t = t * (1. / t.length());
            // the third nearly holds the first two's tangent
            let side = { let s = t.cross(g.v()); s * (1. / s.length()) };
            let d = g.l(1e-8, 1.);
            let n2 = side * d.cos() + t * d.sin();
            let n1 = if g.k(3) == 0 { let m = n0 * g.l(1e-5, 1.).cos() + n1 * g.l(1e-5, 1.); m * (1. / m.length()) } else { n1 };
            let (Some(a), Some(b), Some(c)) = (through(&mut g, p, n0, scale), through(&mut g, p, n1, scale), through(&mut g, p, n2, scale)) else { continue };
            let fs = [&a.2, &b.2, &c.2];
            if fs.iter().any(|f| f(p).abs() > 1e-10 * scale.max(1e-3)) { continue; }
            asked += 1;
            // the crossing as found: up to 10 nm off
            let off = [0., g.l(1e-12, 1e-8)][g.k(2)];
            let at = p + g.v() * off;
            let Some(reach) = same_within([&a.1, &b.1, &c.1], at) else { continue };
            proved += 1;
            for k in 0..14 {
                let way = if k < 10 { t * if k % 2 == 0 { 1. } else { -1. } } else { g.v() };
                let dist = match k { 0 | 1 => reach * g.u(0.2, 1.1), 2 | 3 => reach * g.u(1., 4.), _ => reach.max(1e-3 * scale) * g.l(0.1, 50.) };
                let Some(q) = root(&fs, p + way * dist, reach.max(dist)) else { continue };
                let gap = q.distance(p);
                if gap < 1e-7 * reach.max(1e-9) || gap < 1e-12 { continue; }
                pairs += 1;
                // the other corner's crossing, no further off than this one
                let r = q.distance(at) / reach;
                if r < 20. { near += 1; }
                if r < tight { tight = r; println!("RV seed {seed}: second corner at {r:.4} of the reach {reach:.3e}, scale {scale:.1e}, {:?} {:?} {:?}", a.0, b.0, c.0); }
                if r < 1. - 1e-9 { broken += 1; *kinds.entry(format!("{:?}", [&a.0, &b.0, &c.0].map(|k| format!("{k:?}").chars().take(3).collect::<String>()))).or_insert(0) += 1; }
            }
        }
        println!("RV {asked} corners, {proved} with a reach, {pairs} second corners found, {near} within 20 reaches, {broken} INSIDE the reach; nearest {tight:.4} {kinds:?}");
    }
}
