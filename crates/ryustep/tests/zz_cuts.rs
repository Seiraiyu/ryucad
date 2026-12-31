//! Scratch: the bytes written of random shallow cuts, five kinds of wall.
use rayon::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::*;
use ryukei::name::OpKey;
use ryukei::{primitive, topo::Body};
use ryukei_testkit::Lcg;
use ryustep::{Product, ReadOptions, WriteModel, WriteOptions, read, write};
fn nose(r: f64, h: f64, lean: f64, up: f64) -> Option<Body> {
    use ryukei::sweep::*;
    let kv = KnotVector::clamped(2, &[0.0, 1.0], &[3, 3]).ok()?;
    let c = Curve2::Nurbs2(std::sync::Arc::new(NurbsCurve2::new(kv, vec![Point2::new(r, 0.0), Point2::new(r * lean, h * up), Point2::new(0.0, h)], None).ok()?));
    let line = |k: u128, a: Point2, b: Point2| Segment { key: SegmentKey(k), curve: Curve2::Line2(Line2::through(a, b).unwrap()), t0: 0.0, t1: a.distance(b) };
    let (o, base, tip) = (Point2::ORIGIN, Point2::new(r, 0.0), Point2::new(0.0, h));
    let (x, z) = (Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
    let p = ValidProfile::new(Profile { frame: Frame::new(Point3::ORIGIN, x.cross(z), x).ok()?, loops: vec![Loop { key: LoopKey(1), segments: vec![line(1, o, base), Segment { key: SegmentKey(2), curve: c, t0: 0.0, t1: 1.0 }, line(3, tip, o)] }] }).ok()?;
    Some(revolve(OpKey(5), &p, Axis::new(Point3::ORIGIN, z).ok()?, 0.0, core::f64::consts::TAU).ok()?.0)
}
fn model(b: &Body) -> WriteModel { WriteModel { products: vec![Product { id: "p".into(), name: "p".into(), bodies: vec![b.clone()], children: vec![], ..Default::default() }] } }
#[test]
fn cuts() {
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let (from, n) = (env("FROM", 0), env("N", 2000));
    let names = ["cone", "cylinder", "sphere", "torus", "cone", "cylinder", "sphere", "torus", "spline"];
    let only = std::env::var("KIND").ok();
    let list: Option<Vec<u64>> = std::env::var("LIST").ok().map(|l| l.split(',').map(|x| x.parse().unwrap()).collect());
    use std::sync::atomic::{AtomicU64, Ordering};
    let split = AtomicU64::new(0);
    (from..from + n).into_par_iter().for_each(|i| {
        let kind = names[(i % 9) as usize];
        if only.as_ref().is_some_and(|o| o != kind) || list.as_ref().is_some_and(|l| !l.contains(&i)) { return; }
        let r = std::panic::catch_unwind(|| {
            let mut g = Lcg::new(i * 1_000_003 + 27);
            for _ in 0..8 { g.next_f64(0.0, 1.0); }
            let base = 0.005 * ryukei::math::exp(g.next_f64(0.0, 1.0) * 3.0);
            let (u, tau) = (g.next_f64(0.0, 1.0), core::f64::consts::TAU);
            let id = Rigid::IDENTITY;
            let shape = g.next_f64(0.0, 1.0);
            // A point of the wall in the xz plane, its outward normal.
            let (body, at, up) = match kind {
                "cone" => { let h = base * (0.5 + 2.5 * shape); let z = h * (0.1 + 0.7 * u); let l = base.hypot(h); (primitive::cone(OpKey(1), base, h, &id).ok()?.0, [base * (1.0 - z / h), z], [h / l, base / l]) }
                "cylinder" => { let h = base * (0.5 + 2.5 * shape); (primitive::cylinder(OpKey(1), base, h, &id).ok()?.0, [base, h * (0.1 + 0.8 * u)], [1.0, 0.0]) }
                "sphere" => { let (s, c) = ryukei::math::sin_cos((u - 0.5) * 3.0); (primitive::sphere(OpKey(1), base, &id).ok()?.0, [base * c, base * s], [c, s]) }
                "torus" => { let (s, c) = ryukei::math::sin_cos(u * tau); let b = base * (0.15 + 0.6 * shape); (primitive::torus(OpKey(1), base, b, &id).ok()?.0, [base + b * c, b * s], [c, s]) }
                _ => {
                    let h = base * (0.5 + 2.5 * shape); let (lean, tall) = (0.4 + 0.55 * u, 0.3 + 0.6 * shape);
                    let mut b = nose(base, h, lean, tall)?;
                    if i % 2 == 0 { let f = write(&model(&b), &WriteOptions::default()).ok()?; b = read(&f, &ReadOptions { key: OpKey(1), heal: Default::default() }).ok()?.bodies.into_iter().next()?.result.ok()?.0; }
                    let t = g.next_f64(0.1, 0.7); let w = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
                    let (x, z) = (base * (w[0] + w[1] * lean), h * (w[1] * tall + w[2]));
                    let (dx, dz) = (2.0 * base * ((1.0 - t) * (lean - 1.0) - t * lean), 2.0 * h * ((1.0 - t) * tall + t * (1.0 - tall)));
                    let l = dx.hypot(dz); (b, [x, z], [dz / l, -dx / l])
                }
            };
            let rr = base * 0.004 * ryukei::math::exp(g.next_f64(0.0, 1.0) * 4.5);
            let (so, co) = ryukei::math::sin_cos((if g.next_f64(0.0, 1.0) < 0.8 { g.next_f64(0.3, 6.0) } else { g.next_f64(6.0, 45.0) }).to_radians());
            let (ss, cs) = ryukei::math::sin_cos(g.next_f64(0.0, tau));
            let out = Vector3::new(up[0], 0.0, up[1]);
            let z = (Vector3::new(-up[1], 0.0, up[0]) * cs + Vector3::new(0.0, 1.0, 0.0) * ss) * co - out * so;
            let x0 = { let v = z.cross(out); v / v.length() }; let y0 = z.cross(x0);
            let (s, c) = ryukei::math::sin_cos(g.next_f64(0.0, tau));
            // The wall turned about its axis, so its own seam lies anywhere.
            let spin = Rigid::from_frame(&{ let (s, c) = ryukei::math::sin_cos(g.next_f64(0.0, tau)); Frame::new(Point3::ORIGIN, Vector3::new(0.0, 0.0, 1.0), Vector3::new(c, s, 0.0)).ok()? });
            let place = spin.then_after(&Rigid::from_frame(&Frame::new(Point3::new(at[0], 0.0, at[1]), z, x0 * c + y0 * s).ok()?));
            let len = base * 14.0;
            let rod = primitive::cylinder(OpKey(5), rr, len, &Rigid::translation(Vector3::new(0.0, 0.0, -len / 2.0))).ok()?.0;
            if env("PARAMS", 0) == 1 { let m = Rigid::from_frame(&Frame::new(Point3::new(at[0], 0.0, at[1]), z, x0 * c + y0 * s).unwrap()); let (o, zz, xx) = (place.apply_point(Point3::ORIGIN), place.apply_point(Point3::new(0.0, 0.0, 1.0)) - place.apply_point(Point3::ORIGIN), place.apply_point(Point3::new(1.0, 0.0, 0.0)) - place.apply_point(Point3::ORIGIN)); let _ = m; eprintln!("P {i} base {base:?} h {:?} r {rr:?} o {o:?} z {zz:?} x {xx:?}", base * (0.5 + 2.5 * shape)); }
            let op = [BooleanOp::Subtract, BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite][(g.next_f64(0.0, 4.0)) as usize & 3];
            let b = match boolean(OpKey(9), op, &body, &[Tool { body: &rod, place, key: ToolKey(1) }]) { Ok(b) => b.0, Err(_) => return Some("CUTREFUSED".into()) };
            if b.faces().next().is_none() { return Some("EMPTY".into()); }
            Some(match write(&model(&b), &WriteOptions::default()) {
                Err(e) => format!("REFUSED {e:?}").replace(' ', "").chars().take(60).collect(),
                Ok(f) => {
                    if let Ok(d) = std::env::var("DUMP") { std::fs::write(format!("{d}/{i}.stp"), &f).unwrap(); }
                    let h = f.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &x| (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3));
                    if env("READ", 0) == 0 { return Some(format!("{h:016x}")); }
                    let vol = |b: &Body| ryukei::measure::mass(b, 1.0, &ryukei::measure::MassOptions { chord: Some(base * 1e-3), ..Default::default() }).map_or(f64::NAN, |m| m.volume.value());
                    let back = read(&f, &ReadOptions { key: OpKey(5), heal: Default::default() }).ok().and_then(|m| m.bodies.into_iter().next()).map(|x| x.result);
                    format!("{h:016x} {}", match back { Some(Ok(x)) => format!("read faces {} of {} check {} volume/{:.6}", x.0.faces().count(), b.faces().count(), ryukei::check::check(&x.0).len(), vol(&x.0) / vol(&b)), Some(Err(e)) => format!("UNREAD {e:?}").chars().take(90).collect(), None => "UNREAD".into() })
                }
            })
        });
        split.fetch_add(1, Ordering::Relaxed);
        println!("K {kind} {i} {}", match r { Err(_) => "PANIC".into(), Ok(None) => "NONE".into(), Ok(Some(s)) => s });
    });
}
