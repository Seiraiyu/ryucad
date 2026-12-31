//! Scratch: holes whose edge doubles back: do they mesh, go through STEP,
//! take another cut? MODE=shallow (the leaning set's holes) or angles.
use rayon::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::check;
use ryukei::geom::{Curve, Frame, Point3, Rigid, Vector3};
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei_testkit::Lcg;
use ryustep::{Product, ReadOptions, WriteModel, WriteOptions, read, write};
fn env(k: &str, d: u64) -> u64 {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}
fn back(b: &Body) -> bool {
    b.edges().any(|e| {
        let Some(Curve::Nurbs(c)) = b.curve(b.edge(e).unwrap().curve) else { return false };
        let mut last: Option<Vector3> = None;
        let mut bad = false;
        for w in c.knots().flat().windows(2).filter(|w| w[1] > w[0]) {
            for k in 0..8 {
                let d = c.eval(w[0] + (w[1] - w[0]) * f64::from(k) / 8.0).d1;
                bad |= last.is_some_and(|l| l.dot(d) <= 0.0);
                last = Some(d);
            }
        }
        bad
    })
}
fn mesh(b: &Body, diag: f64, frac: f64, angle: f64) -> &'static str {
    match tessellate(b, &MeshParams::new((diag * frac).max(1e-7), angle)) {
        Err(_) => "err",
        Ok(m) if m.faults.is_empty() => "ok",
        Ok(_) => "FACEMISSING",
    }
}
fn step(b: &Body) -> &'static str {
    let model = WriteModel {
        products: vec![Product { id: "p".into(), name: "p".into(), bodies: vec![b.clone()], children: vec![], ..Default::default() }],
    };
    let bytes = match write(&model, &WriteOptions::default()) { Ok(b) => b, Err(e) => { eprintln!("WERR {e:?}"); return "WRITEFAIL" } };
    let Ok(m) = read(&bytes, &ReadOptions { key: OpKey(5), heal: Default::default() }) else { return "READFAIL" };
    match m.bodies.first().map(|x| &x.result) {
        Some(Ok(r)) if check(&r.0).is_empty() => "ok",
        Some(Ok(_)) => "INVALID",
        _ => "READFAIL",
    }
}
#[test]
fn export() {
    let shallow = std::env::var("MODE").is_ok_and(|m| m == "shallow");
    let (holes, turns, seed, every) = (env("HOLES", 40), env("TURNS", 24), env("SEED", 1), env("EVERY", 1));
    let rows: Vec<String> = (0..holes * turns).into_par_iter().filter(|k| k % every == 0 && std::env::var("ONLY_HOLES").map_or(true, |o| o.split(',').any(|h| h == (k / turns).to_string()))).map(|k| {
        let (i, turn) = (k / turns, k % turns);
        let mut g = Lcg::new(seed * 1_000_003 + i);
        for _ in 0..8 { g.next_f64(0.0, 1.0); }
        let base = 0.005 * ryukei::math::exp(g.next_f64(0.0, 1.0) * 3.688_879_454);
        let tall = base * g.next_f64(0.5, 3.0);
        let r = base * 0.004 * ryukei::math::exp(g.next_f64(0.0, 1.0) * 2.7);
        let zc = tall * g.next_f64(0.1, 0.8);
        let round = !shallow && i % 2 == 1; // a cylinder's wall, else a cone's
        let slant = (base * base + tall * tall).sqrt();
        let (up, inward, at) = if round {
            (Vector3::new(0.0, 0.0, 1.0), Vector3::new(-1.0, 0.0, 0.0), base)
        } else {
            (Vector3::new(-base / slant, 0.0, tall / slant), Vector3::new(-tall / slant, 0.0, -base / slant), base * (1.0 - zc / tall))
        };
        let bands = [(5.0, 10.0), (10.0, 20.0), (20.0, 45.0), (45.0, 85.0), (90.0, 90.0)];
        let band = (i / 2 % 5) as usize;
        let off = if shallow { g.next_f64(0.3, 5.0) } else { let (a, b) = bands[band]; if a == b { g.next_f64(0.0, 1.0); a } else { g.next_f64(a, b) } };
        let (so, co) = ryukei::math::sin_cos(off.to_radians());
        let (sr, cr) = ryukei::math::sin_cos((g.next_f64(-40.0, 40.0) * if shallow { 1.0 } else { 4.5 }).to_radians());
        let z = (up * cr + Vector3::new(0.0, 1.0, 0.0) * sr) * co + inward * so;
        let o = Point3::new(at, 0.0, zc);
        let x0 = z.cross(Vector3::new(0.0, 0.0, 1.0));
        let x0 = if x0.length() < 1e-6 { Vector3::new(1.0, 0.0, 0.0) } else { x0 / x0.length() };
        let y0 = z.cross(x0);
        let a = (turn as f64) * core::f64::consts::TAU / (turns as f64) + 0.01;
        let (s, c) = ryukei::math::sin_cos(a);
        let len = 6.0 * (base + tall);
        let part = if round { primitive::cylinder(OpKey(1), base, tall, &Rigid::IDENTITY) } else { primitive::cone(OpKey(1), base, tall, &Rigid::IDENTITY) }.unwrap().0;
        let mid = Rigid::translation(Vector3::new(0.0, 0.0, -len / 2.0));
        let rod = primitive::cylinder(OpKey(5), r, len, &mid).unwrap().0;
        let place = Rigid::from_frame(&Frame::new(o, z, x0 * c + y0 * s).unwrap());
        let t = Tool { key: ToolKey(1), body: &rod, place };
        let kind = if shallow { "shallow".into() } else { format!("{}{}-{}", if round { "cylinder" } else { "cone" }, bands[band].0, bands[band].1) };
        let head = format!("X {i} {turn} {kind}");
        let Ok((b, _)) = boolean(OpKey(100), BooleanOp::Subtract, &part, &[t]) else { return format!("{head} refused - - - - -") };
        if b.faces().count() == part.faces().count() { return format!("{head} same - - - - -"); }
        let k = back(&b);
        let word = if k { "BACK" } else { "fine" };
        if !shallow { return format!("{head} {word} - - - - -"); }
        let diag = (8.0 * base * base + tall * tall).sqrt();
        let pi = core::f64::consts::PI;
        if env("STEPONLY", 0) == 1 {
            let why = match ryukei::heal::seamed(&b, WriteOptions::default().pipe_tolerance) { Ok(_) => "-".to_string(), Err(e) => format!("{e:?}").replace(' ', "") };
            return format!("{head} {word} - - - {} - {why}", step(&b));
        }
        // The next cut: a slab off the side of the part the hole is in.
        let slab = primitive::block(OpKey(9), 4.0 * base, 4.0 * base, tall, &Rigid::translation(Vector3::new(-2.0 * base, 0.123 * r, zc))).unwrap().0;
        let s = Tool { key: ToolKey(2), body: &slab, place: Rigid::IDENTITY };
        let next = match boolean(OpKey(101), BooleanOp::Subtract, &b, &[s]) { Err(_) => "NEXTREFUSED", Ok((n, _)) if check(&n).is_empty() => "ok", _ => "NEXTINVALID" };
        format!("{head} {word} {} {} {} {} {next}", mesh(&b, diag, 1e-2, pi / 4.0), mesh(&b, diag, 5e-4, pi / 12.0), mesh(&b, diag, 1.25e-4, pi * 8.0 / 180.0), step(&b))
    }).collect();
    for l in rows { println!("{l}"); }
}
