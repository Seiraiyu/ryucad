p='crates/ryukei/src/intersect/ss_trace.rs'; s=open(p).read()
t=r'''
    struct Rv(u64);
    impl Rv {
        fn n(&mut self, m: u64) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 20) % m }
        fn u(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.n(1 << 40) as f64 / (1u64 << 40) as f64 }
    }
    fn rv_one(seed: u64) -> Option<String> {
        let mut g = Rv(seed.wrapping_mul(0x9e3779b97f4a7c15) | 1); for _ in 0..4 { g.n(2); }
        let mm = 1e-3; let big = g.u(0.5, 8.0) * mm;
        let z = frame((0.0, 0.0, 0.0), (0.0, 0.0, 1.0));
        let half: f64 = [0.0, 0.1, 0.25, 0.7, -0.3][g.n(5) as usize];
        // The wall, and a point on it with its normal and a direction along it.
        let turn = [0.0, 0.5, 1.5707963267948966, 2.6, 4.0][g.n(5) as usize]; let (st, ct) = crate::math::sin_cos(turn);
        let (sh, ch) = crate::math::sin_cos(half); let b = big * [0.2, 0.5][g.n(2) as usize];
        let (wall, wk, o, nn, al) = match g.n(5) {
            0 | 1 => (if half == 0.0 { Surface::Cylinder(Cylinder::new(z, big).ok()?) } else { Surface::Cone(Cone::new(z, big, half).ok()?) }, "round", Point3::new(ct * big, st * big, 0.0), Vector3::new(ct * ch, st * ch, -sh), Vector3::new(ct * sh, st * sh, ch)),
            2 => (Surface::Torus(Torus::new(z, big, b).ok()?), "torus", Point3::new(ct * big, st * big, b), Vector3::new(0.0, 0.0, 1.0), Vector3::new(-st, ct, 0.0)),
            3 => (Surface::Torus(Torus::new(z, big, b).ok()?), "torusout", Point3::new(ct * (big + b), st * (big + b), 0.0), Vector3::new(ct, st, 0.0), Vector3::new(0.0, 0.0, 1.0)),
            _ => (Surface::Sphere(Sphere::new(z, big).ok()?), "ball", Point3::new(ct * big, st * big, 0.0), Vector3::new(ct, st, 0.0), Vector3::new(0.0, 0.0, 1.0)),
        };
        let gap = [0.0, 0.0, 1e-16, 1e-13, 1e-12, -1e-12, 1e-10, -1e-10, 3e-9, -3e-9, 1e-7, -1e-7, 1e-5, -1e-5][g.n(14) as usize];
        let lean = [0.0, 0.0, 0.0, 1e-12, 1e-9, 1e-6, 1e-3, 0.3, 1.5707963267948966][g.n(9) as usize]; let (sl, cl) = crate::math::sin_cos(lean);
        let side = nn.cross(al); let dir = al * cl + side * sl;
        let r = big * [0.13, 0.3, 0.77, 1.0, 1.6][g.n(5) as usize]; let sgn = if g.n(2) == 0 { 1.0 } else { -1.0 };
        let c = o + nn * (sgn * (r + gap)); let v = |p: Point3| (p.x, p.y, p.z); let d = (dir.x, dir.y, dir.z);
        let (pin, pk) = match g.n(5) {
            0 | 1 | 2 => (Surface::Cylinder(Cylinder::new(frame(v(c), d), r).ok()?), "pin"),
            3 => (Surface::Sphere(Sphere::new(frame(v(c), d), r).ok()?), "ball"),
            _ => { let h: f64 = [0.1, 0.25, -0.25][g.n(3) as usize]; let (a, b) = crate::math::sin_cos(h); let ax = dir * b + nn * (sgn * a); let c = o + nn * (sgn * gap) + (nn * (sgn * b) - dir * a) * r; (Surface::Cone(Cone::new(frame(v(c), (ax.x, ax.y, ax.z)), r, h).ok()?), "cone") }
        };
        let e = [0.3, 1.0, 3.0][g.n(3) as usize] * big; let region = Box3::new(Point3::new(o.x - e, o.y - e, o.z - e), Point3::new(o.x + e, o.y + e, o.z + e));
        let (a, b) = if g.n(2) == 0 { (&pin, &wall) } else { (&wall, &pin) };
        if !(wk == "round" || wk.starts_with("torus")) { return None; }
        let mut capped = String::new();
        for cap in [2_000u64, 20_000, 100_000, 400_000] { let w = crate::work::Work::unlimited().with_budget(cap); let m = Meter::new(&w); let s = crate::intersect::ss::surface_surface_in(a, b, &region, &m); capped.push_str(&match &s { Ok(x) => format!("{:016x},", format!("{x:?}").bytes().fold(0xcbf29ce484222325u64, |h, c| (h ^ c as u64).wrapping_mul(0x100000001b3))), Err(f) => format!("{f:?},").replace(' ', "") }); }
        let t0 = std::time::Instant::now(); let m = Meter::free(); // unmetered: a probe
        let t = trace(a, b, &region, &m); let ms = t0.elapsed().as_millis();
        let h = format!("{t:?}").bytes().fold(0xcbf29ce484222325u64, |h, c| (h ^ c as u64).wrapping_mul(0x100000001b3));
        Some(format!("{seed} {wk}/{pk}/{half}/g{gap:e}/l{lean:e}/e{:.1} {} {h:016x} {ms}", e / big, format!("{capped}{}", match &t { Ok(t) => format!("ok{}b{}p", t.branches.len(), t.points.len()), Err(f) => format!("{f:?}").replace(' ', "") })))
    }
    #[test]
    fn rv_trace() {
        use rayon::prelude::*;
        let v = |k: &str, d: u64| std::env::var(k).map_or(d, |v| v.parse().unwrap()); let (from, secs, t0) = (v("RV_FROM", 1), v("RV_SECS", 20), std::time::Instant::now());
        (0..4u64).into_par_iter().for_each(|w| { let mut i = from + w; while t0.elapsed().as_secs() < secs { if let Some(l) = rv_one(i) { println!("\nL {l}"); } i += 4; } });
    }
'''
i=s.index("mod tests {\n    use super::*;")+len("mod tests {\n    use super::*;"); s=s[:i]+"\n"+t+s[i:]
open(p,'w').write(s)
