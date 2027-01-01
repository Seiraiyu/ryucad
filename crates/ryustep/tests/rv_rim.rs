//! Review probe: random holes near rims, through STEP and back.
use ryukei::check::check;
use ryukei::geom::{
    Circle2, Curve2, Ellipse2, Frame, Frame2, KnotVector, NurbsCurve2, Point2, Point3, Vector2,
    Vector3,
};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
use ryukei::topo::Body;
use ryukei_testkit::Lcg;
use ryustep::{LengthUnit, Product, ReadOptions, WriteModel, WriteOptions, read, write};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

const TAU: f64 = core::f64::consts::TAU;

struct Case {
    body: Body,
    size: f64,
    note: String,
}

fn log(g: &mut Lcg, lo: f64, hi: f64) -> f64 {
    lo * (hi / lo).powf(g.next_f64(0.0, 1.0))
}

fn ring(k: u128, curve: Curve2) -> Loop {
    let [t0, t1] = curve.domain();
    let t1 = curve.period().map_or(t1, |p| t0 + p);
    Loop { key: LoopKey(k), segments: vec![Segment { key: SegmentKey(k), curve, t0, t1 }] }
}

fn circle(c: Point2, r: f64, a: f64) -> Curve2 {
    let f = Frame2::new(c, Vector2::new(a.cos(), a.sin()), true).unwrap();
    Curve2::Circle2(Circle2::new(f, r).unwrap())
}

/// Points round `c`, and the way in at each.
fn samples(c: &Curve2, n: usize) -> Vec<Point2> {
    let [t0, t1] = c.domain();
    let t1 = c.period().map_or(t1, |p| t0 + p);
    (0..n).map(|i| c.point(t0 + (t1 - t0) * i as f64 / n as f64)).collect()
}

/// A prism on `rim` with up to `most` holes near it.
fn prism(g: &mut Lcg, rim: Curve2, size: f64, most: usize, seeds: Option<Vec<(Point2, f64)>>) -> Option<Case> {
    let pts = samples(&rim, 4000);
    let area: f64 = (0..pts.len()).map(|i| { let (a, b) = (pts[i], pts[(i + 1) % pts.len()]); a.x * b.y - a.y * b.x }).sum();
    let mut holes: Vec<(Point2, f64)> = vec![];
    let mut note = String::new();
    match seeds {
        Some(s) => holes = s,
        None => {
            let want = 1 + (g.next_u64() % most as u64) as usize;
            for _ in 0..want * 6 {
                if holes.len() == want { break; }
                let i = (g.next_u64() % 4000) as usize;
                let (p, q) = (pts[i], pts[(i + 1) % 4000]);
                let d = q - p;
                let l = d.length();
                let side = area.signum();
                let inward = Vector2::new(-d.y / l * side, d.x / l * side);
                // Clearance from the rim, and a radius.
                let gap = log(g, 1e-6, 0.05 * size);
                let r = log(g, 2e-5_f64.max(1e-4 * size), 0.03 * size);
                let c = p + inward * (gap + r);
                let near = pts.iter().map(|x| (*x - c).length()).fold(f64::MAX, f64::min);
                if near < r + 0.5 * gap { continue; }
                if holes.iter().any(|h| (h.0 - c).length() < h.1 + r + 1e-5) { continue; }
                note += &format!("gap={gap:.2e},r={r:.2e};");
                holes.push((c, r));
            }
        }
    }
    if holes.is_empty() { return None; }
    let mut loops = vec![ring(1, rim)];
    for (k, (c, r)) in holes.iter().enumerate() {
        loops.push(ring(k as u128 + 2, circle(*c, *r, g.next_f64(0.0, TAU))));
    }
    let v = |g: &mut Lcg| Vector3::new(g.next_f64(-1.0, 1.0), g.next_f64(-1.0, 1.0), g.next_f64(-1.0, 1.0));
    let o = v(g) * (0.5 * size);
    let frame = match g.next_u64() % 3 {
        0 => Frame::WORLD,
        _ => Frame::new(Point3::new(o.x, o.y, o.z), v(g), v(g)).ok()?,
    };
    let profile = ValidProfile::new(Profile { frame, loops }).ok()?;
    let body = extrude(OpKey(1), &profile, frame.z().get(), 0.0, 0.1 * size).ok()?.0;
    Some(Case { body, size, note })
}

fn blob(points: Vec<Point2>) -> Option<Curve2> {
    let n = points.len();
    let knots: Vec<f64> = (0..=n).map(|i| i as f64).collect();
    let k = KnotVector::periodic(3, &knots, &vec![1; n + 1]).ok()?;
    Some(Curve2::Nurbs2(Arc::new(NurbsCurve2::new(k, points, None).ok()?)))
}

/// An outline of one spline: a plate with a tab, a hole in the tab.
fn tab(g: &mut Lcg) -> Option<Case> {
    let mm = 1e-3;
    let (w, h) = (g.next_f64(40.0, 120.0).round(), g.next_f64(30.0, 80.0).round());
    let (tw, tl) = (g.next_f64(5.0, 14.0).round(), g.next_f64(5.0, 15.0).round());
    let x = g.next_f64(3.0, w - tw - 3.0).round();
    let c = [(0.0, 0.0), (w, 0.0), (w, h), (x + tw, h), (x + tw, h + tl), (x, h + tl), (x, h), (0.0, h)];
    let mut pts = vec![];
    for i in 0..c.len() {
        let (a, b) = (c[i], c[(i + 1) % c.len()]);
        let l = (b.0 - a.0).abs() + (b.1 - a.1).abs();
        for j in 0..l as usize {
            let t = j as f64 / l;
            pts.push(Point2::new((a.0 + (b.0 - a.0) * t) * mm, (a.1 + (b.1 - a.1) * t) * mm));
        }
    }
    let turn = (g.next_u64() % pts.len() as u64) as usize;
    pts.rotate_left(turn);
    let rim = blob(pts)?;
    let hole = (Point2::new((x + 0.5 * tw) * mm, (h + 0.5 * tl) * mm), 0.25 * tw.min(tl) * mm);
    let mut q = prism(g, rim, 0.1, 1, Some(vec![hole]))?;
    q.note = format!("{w}x{h} tab {tw}x{tl} at {x}");
    Some(q)
}

fn make(fam: &str, seed: u64) -> Option<Case> {
    let mut g = Lcg::new(0x2855_0000 + seed);
    let g = &mut g;
    match fam {
        "disc" => {
            let r = log(g, 2e-3, 2.0);
            let rim = circle(Point2::new(0.0, 0.0), r, g.next_f64(0.0, TAU));
            prism(g, rim, r, 6, None)
        }
        "ellipse" => {
            let a = log(g, 2e-3, 1.0);
            let b = a / g.next_f64(1.05, 8.0);
            let t = g.next_f64(0.0, TAU);
            let f = Frame2::new(Point2::new(0.0, 0.0), Vector2::new(t.cos(), t.sin()), true).unwrap();
            prism(g, Curve2::Ellipse2(Ellipse2::new(f, a, b).ok()?), b, 6, None)
        }
        "wavy" => {
            let r = log(g, 5e-3, 0.5);
            let n = 8 + (g.next_u64() % 30) as usize;
            let pts = (0..n).map(|i| {
                let t = TAU * i as f64 / n as f64;
                let q = r * g.next_f64(0.7, 1.3);
                Point2::new(q * t.cos(), q * t.sin())
            }).collect();
            prism(g, blob(pts)?, 0.3 * r, 4, None)
        }
        _ => tab(g),
    }
}

fn to_step(b: &Body, unit: LengthUnit) -> Vec<u8> {
    let m = WriteModel { products: vec![Product { id: "p".into(), name: "p".into(), bodies: vec![b.clone()], ..Default::default() }] };
    write(&m, &WriteOptions { unit, ..Default::default() }).unwrap()
}

/// The file with some planar faces' bounds run the other way.
fn flipped(g: &mut Lcg, bytes: &[u8]) -> Vec<u8> {
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let ents: BTreeMap<u64, &str> = text.split(";").filter_map(|l| {
        let (id, rest) = l.trim().strip_prefix('#')?.split_once('=')?;
        Some((id.trim().parse().ok()?, rest.trim()))
    }).collect();
    let ids = |s: &str| -> Vec<u64> {
        s.split('#').skip(1).filter_map(|x| x.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()).collect()
    };
    let mut out = text.clone();
    for e in ents.values() {
        if !e.starts_with("ADVANCED_FACE") { continue; }
        let r = ids(e);
        let (surface, bounds) = r.split_last().unwrap();
        if !ents[surface].starts_with("PLANE") { continue; }
        for b in bounds {
            if g.next_u64() >> 63 == 0 { continue; }
            let was = ents[b];
            let now = if was.contains(".T.") { was.replace(".T.", ".F.") } else { was.replace(".F.", ".T.") };
            let at = out.find(&format!("#{b}={was}")).or_else(|| out.find(was)).unwrap();
            let end = at + out[at..].find(';').unwrap();
            let line = out[at..end].replace(was, &now);
            out.replace_range(at..end, &line);
        }
    }
    out.into_bytes()
}

fn volume(b: &Body, size: f64) -> Result<(f64, f64), String> {
    mass(b, 1.0, &MassOptions { chord: Some(1e-2 * size), ..Default::default() })
        .map(|m| (m.volume.value(), m.volume.bound())).map_err(|e| format!("{e}"))
}

fn judge(c: &Case, bytes: &[u8], plain: bool) -> String {
    let short = |e: String| e.chars().take(110).collect::<String>().replace(' ', "_");
    let m = match read(bytes, &ReadOptions { key: OpKey(5), heal: Default::default() }) {
        Ok(m) => m,
        Err(e) => return format!("refused {}", short(format!("{e}"))),
    };
    if m.bodies.len() != 1 { return format!("WRONG bodies={}", m.bodies.len()); }
    let (b, _, rep) = match &m.bodies[0].result {
        Ok(x) => x,
        Err(e) => return format!("refused {}", short(format!("{e}"))),
    };
    if !check(b).is_empty() { return "WRONG check".into(); }
    if plain && !(rep.reversed.is_empty() && rep.turned.is_empty()) {
        return format!("WRONG reversed={},turned={}", rep.reversed.len(), rep.turned.len());
    }
    match (volume(&c.body, c.size), volume(b, c.size)) {
        (Ok(a), Ok(z)) if (a.0 - z.0).abs() <= 1e-7 * a.0.abs() => "right".into(),
        (Ok(a), Ok(z)) => format!("WRONG volume={:.9e}/{:.9e}", a.0, z.0),
        (Err(_), _) => "nomass".into(),
        (_, Err(e)) => format!("WRONG nomass:{}", short(e)),
    }
}

/// A flipped file's body against the plain file's, as STEP writes them.
fn alike(a: &[u8], b: &[u8]) -> String {
    let get = |x: &[u8]| -> Option<Vec<u8>> {
        let m = read(x, &ReadOptions { key: OpKey(5), heal: Default::default() }).ok()?;
        Some(to_step(&m.bodies[0].result.as_ref().ok()?.0, LengthUnit::Meter))
    };
    match (get(a), get(b)) {
        (Some(x), Some(y)) if x == y => "same".into(),
        (Some(x), Some(y)) => {
            let (x, y) = (String::from_utf8(x).unwrap(), String::from_utf8(y).unwrap());
            let d = x.lines().zip(y.lines()).find(|l| l.0 != l.1);
            format!("DIFFER {d:?}")
        }
        (Some(_), None) => "flipped_refused".into(),
        _ => "refused".into(),
    }
}

#[test]
fn same() {
    let fam = std::env::var("RV_FAM").unwrap();
    let (lo, n): (u64, u64) = (std::env::var("RV_LO").unwrap().parse().unwrap(), std::env::var("RV_N").unwrap().parse().unwrap());
    let next = std::sync::atomic::AtomicU64::new(lo);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if k >= lo + n { break; }
                let Some(c) = make(&fam, k) else { continue };
                let unit = if k % 2 == 0 { LengthUnit::Meter } else { LengthUnit::Millimeter };
                let bytes = to_step(&c.body, unit);
                for j in 0..3 {
                    let mut g = Lcg::new(0x770 + 1000 * j + k);
                    println!("SAM {k} {} {}", alike(&bytes, &flipped(&mut g, &bytes)), c.note);
                }
            });
        }
    });
}

#[test]
fn rims() {
    let fam = std::env::var("RV_FAM").unwrap_or("disc".into());
    if fam == "time" { return times(); }
    let n: u64 = match fam.as_str() { "disc" => 1500, "ellipse" => 1500, "wavy" => 500, _ => 250 };
    let next = std::sync::atomic::AtomicU64::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if k >= n { break; }
                let Some(c) = make(&fam, k) else { println!("RVL {k} none skipped"); continue };
                let unit = if k % 2 == 0 { LengthUnit::Meter } else { LengthUnit::Millimeter };
                let bytes = to_step(&c.body, unit);
                let p = judge(&c, &bytes, true);
                println!("RVL {k} plain {p} {}", c.note);
                let mut g = Lcg::new(0x77 + k);
                let f = judge(&c, &flipped(&mut g, &bytes), false);
                println!("RVL {k} flipped {f} {}", c.note);
            });
        }
    });
}

/// Many holes by one round rim; a rim of many arcs isn't needed: each loop
/// read more finely costs its own edges.
fn times() {
    for (holes, gap) in [(60usize, 1e-3), (600, 1e-3), (600, 1e-6), (2000, 1e-6)] {
        let r = 0.5;
        let h = 0.25 * TAU * r / holes as f64;
        let h = h.min(2e-3);
        let seeds = (0..holes).map(|i| {
            let t = TAU * i as f64 / holes as f64;
            let d = r - gap - h;
            (Point2::new(d * t.cos(), d * t.sin()), h)
        }).collect();
        let mut g = Lcg::new(1);
        let rim = circle(Point2::new(0.0, 0.0), r, 0.3);
        let Some(c) = prism(&mut g, rim, r, 1, Some(seeds)) else { println!("RVL none {holes}"); continue };
        let bytes = to_step(&c.body, LengthUnit::Millimeter);
        for (what, b) in [("plain", bytes.clone()), ("flipped", flipped(&mut g, &bytes))] {
            let t = Instant::now();
            let m = read(&b, &ReadOptions { key: OpKey(5), heal: Default::default() });
            let took = t.elapsed();
            let ok = m.map(|m| m.bodies[0].result.as_ref().map(|x| (x.2.reversed.len(), x.2.turned.len())).map_err(|e| format!("{e}")));
            println!("RVL {holes} holes, gap {gap}, {what}: {took:?} {ok:?}");
        }
    }
}

/// Whether a file as written has any loop or face turned, and nothing else.
#[test]
fn turned() {
    let fam = std::env::var("RV_FAM").unwrap();
    let n: u64 = std::env::var("RV_N").unwrap().parse().unwrap();
    let lo: u64 = std::env::var("RV_LO").unwrap().parse().unwrap();
    let next = std::sync::atomic::AtomicU64::new(lo);
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if k >= lo + n { break; }
                let Some(c) = make(&fam, k) else { continue };
                let m = read(&to_step(&c.body, LengthUnit::Meter), &ReadOptions { key: OpKey(5), heal: Default::default() }).unwrap();
                let w = match &m.bodies[0].result {
                    Ok((_, _, r)) if r.reversed.is_empty() && r.turned.is_empty() => "kept".to_string(),
                    Ok((_, _, r)) => format!("TURNED {} {}", r.reversed.len(), r.turned.len()),
                    Err(e) => format!("refused {e}"),
                };
                println!("TRN {k} {w} | {}", c.note);
            });
        }
    });
}
