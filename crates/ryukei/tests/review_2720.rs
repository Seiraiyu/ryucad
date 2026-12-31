use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean, boolean_with};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::intersect::face::{ZZ_HITS, ZZ_OFF};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive::{block, cylinder};
use ryukei::topo::Body;
use ryukei::work::Work;
use ryukei_testkit::Lcg;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Arc;
use std::time::{Duration, Instant};
fn put(k: u128, op: BooleanOp, a: &Body, b: &Body, place: Rigid) -> Option<Body> {
    boolean(OpKey(k), op, a, &[Tool { key: ToolKey(1), body: b, place }]).ok().map(|x| x.0)
}
/// Its answer, timed out after `s` seconds.
fn ask(op: BooleanOp, a: &Body, b: &Body, place: Rigid, s: u64) -> (String, Option<Body>, f64) {
    let flag = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    let (f, d) = (flag.clone(), done.clone());
    std::thread::spawn(move || { let t = Instant::now(); while t.elapsed() < Duration::from_secs(s) && !d.load(SeqCst) { std::thread::sleep(Duration::from_millis(20)); } f.store(true, SeqCst); });
    let t = Instant::now();
    let r = boolean_with(OpKey(9), op, a, &[Tool { key: ToolKey(1), body: b, place }], &Work::unlimited().with_cancel(&flag));
    done.store(true, SeqCst);
    let e = t.elapsed().as_secs_f64();
    match r { Ok((x, _)) => (format!("ok f{} e{} v{}", x.faces().count(), x.edges().count(), x.vertices().count()), Some(x), e), Err(e2) => (format!("{e2:?}").chars().take(90).collect(), None, e) }
}
#[test]
fn on_is_off() {
    let n: u64 = std::env::var("N").ok().and_then(|x| x.parse().ok()).unwrap_or(40);
    let limit: u64 = std::env::var("LIMIT").ok().and_then(|x| x.parse().ok()).unwrap_or(45);
    let (mut same, mut fixed, mut slow, mut bad, mut engaged, mut both_err, mut faster) = (0, 0, 0, 0, 0, 0, 0);
    let shard: u64 = std::env::var("SHARD").ok().and_then(|x| x.parse().ok()).unwrap_or(0);
    for seed in shard * 1000..shard * 1000 + n {
        let mut g = Lcg::new((0x2720 + seed).wrapping_mul(0x9E3779B97F4A7C15));
        let mut f = |lo: f64, hi: f64| lo + (hi - lo) * g.next_f64(0., 1.);
        let mm = 1e-3;
        let (dx, dy, dz) = (f(10., 60.), f(60., 500.), f(20., 60.));
        let r = f(4., 0.45 * dz);
        let o = [f(-300., 300.), f(-300., 300.), f(-150., 150.)];
        // how high the stub's axis stands over the block's bottom, in radii
        let h = match (f(0., 1.) * 5.) as u32 { 0 | 1 => r, 2 => r * f(0.3, 0.98), 3 => r + 1e-5 * f(-1., 1.), _ => r * f(1.05, 1.4) };
        let y = o[1] + f(0.3, 0.7) * dy;
        let axis = |r2: f64, len: f64, dh: f64| {
            let fr = Frame::new(Point3::new((o[0] + dx - 5.) * mm, y * mm, (o[2] + h) * mm + dh), Vector3::new(1., 0., 0.), Vector3::new(0., 1., 0.)).unwrap();
            cylinder(OpKey(2), r2, len * mm, &Rigid::from_frame(&fr)).unwrap().0
        };
        let len = f(20., 60.);
        let near = [0., 0.4e-8, -0.4e-8, 0.95e-8, 1.05e-8, 2.2e-8, 5e-8, 1e-6, -1e-6];
        let pick = |x: f64| near[(x * near.len() as f64) as usize];
        let (dr, dh) = (if f(0., 1.) < 0.5 { 0. } else { pick(f(0., 0.999)) }, if f(0., 1.) < 0.5 { 0. } else { pick(f(0., 0.999)) });
        let b0 = block(OpKey(1), dx * mm, dy * mm, dz * mm, &Rigid::translation(Vector3::new(o[0], o[1], o[2]) * mm)).unwrap().0;
        let Some(a) = put(3, BooleanOp::Unite, &b0, &axis(r * mm, len, 0.), Rigid::IDENTITY) else { continue };
        let Some(a2) = put(4, BooleanOp::Unite, &b0, &axis(r * mm + dr, len, dh), Rigid::IDENTITY) else { continue };
        // the tank around it, hollowed by the twin
        let w = f(2., 6.);
        let shell = block(OpKey(5), (dx + w + f(3., 10.)) * mm, (dy + 2. * w) * mm, (dz + 2. * w) * mm, &Rigid::translation(Vector3::new(o[0] - w, o[1] - w, o[2] - w) * mm)).unwrap().0;
        let tank = put(6, BooleanOp::Subtract, &shell, &a2, Rigid::IDENTITY);
        let tilts = [0., 2e-15, -2e-15, 1e-12, 1e-9, 3e-8, 1e-7];
        for (which, other) in [("tank", tank.as_ref()), ("twin", Some(&a2))] {
            let Some(other) = other else { continue };
            let tilt = tilts[(f(0., 0.999) * 7.) as usize];
            let (p, q) = (f(-1., 1.), f(-1., 1.));
            let place = Rigid::from_frame(&Frame::new(Point3::ORIGIN, Vector3::new(q * tilt, p * tilt, 1.), Vector3::new(1., 0., -q * tilt)).unwrap());
            let op = [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Unite][(f(0., 0.999) * 3.) as usize];
            ZZ_OFF.store(false, SeqCst);
            let h0 = ZZ_HITS.load(SeqCst);
            let (on, xb, t1) = ask(op, &a, other, place, 120);
            if ZZ_HITS.load(SeqCst) == h0 { continue; }
            engaged += 1;
            ZZ_OFF.store(true, SeqCst);
            let (off, yb, t0) = ask(op, &a, other, place, limit);
            ZZ_OFF.store(false, SeqCst);
            let tag = format!("seed {seed} {which} {op:?} tilt {tilt:e} dr {dr:e} dh {dh:e} h/r {:.6} | on {on} {t1:.2}s | off {off} {t0:.2}s", h / r);
            if t0 > 5. * t1 + 0.5 { faster += 1; }
            if off == on {
                if let (Some(x), Some(y)) = (xb, yb) {
                    let o = MassOptions::default();
                    let v = |b: &Body| mass(b, 1000., &o).map(|m| m.volume).ok();
                    let (vx, vy) = (format!("{:?}", v(&x)), format!("{:?}", v(&y)));
                    if vx != vy { println!("VOL {tag} {vx} {vy}"); }
                    same += 1;
                } else { both_err += 1; }
            } else if off.contains("Cancelled") { slow += 1; if xb.is_none() { println!("SLOW/on refuses {tag}"); }
            } else if off.starts_with("ok") { bad += 1; println!("DIFF {tag}");
            } else { fixed += 1; println!("CHANGED {tag}"); }
        }
    }
    println!("engaged {engaged}: same {same}, same error {both_err}, off timed out {slow}, error to other {fixed}, DIFFERENT from ok {bad}; faster {faster}");
}
