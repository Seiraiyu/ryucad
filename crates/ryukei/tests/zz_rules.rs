//! Prototype: pairs of layouts, and where each saved name of a twin goes.
use ryukei::boolean::{boolean, BooleanOp, Tool, ToolKey};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::name::{zz_get, Name, OpKey};
use ryukei::primitive;
use ryukei::topo::{Body, EntityId};
use std::collections::BTreeMap;
struct Seeds(u64);
impl Seeds {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
    fn of(&mut self, v: &[f64]) -> f64 { v[self.next(v.len())] }
}
fn at(x: f64, y: f64, z: f64) -> Rigid { Rigid::translation(Vector3::new(x, y, z)) }
fn lying(x: f64, y: f64, z: f64, dir: Vector3) -> Rigid {
    let up = Vector3::new(0.0, 0.0, 1.0);
    Rigid::from_frame(&Frame::new(Point3::new(x, y, z), dir, up).unwrap())
}
/// Each twin of a layout: (kind, which set of twins, which of them).
type Twins = BTreeMap<(char, String), Name>;
fn mid(b: &Body, e: ryukei::topo::EdgeId) -> [f64; 3] {
    let x = b.edge(e).unwrap();
    let p = b.curve(x.curve).unwrap().point(0.5 * (x.interval[0] + x.interval[1]));
    [p.x, p.y, p.z]
}
fn near(a: f64, b: f64) -> bool { (a - b).abs() < 1e-7 }
fn collect(b: &Body, edge: impl Fn([f64; 3]) -> Option<String>, vertex: impl Fn([f64; 3]) -> Option<String>, face: impl Fn(&[[f64; 3]]) -> Option<String>) -> Twins {
    let mut t = Twins::new();
    let mut put = |k: char, s: Option<String>, x: EntityId| if let Some(s) = s {
        assert!(t.insert((k, s.clone()), b.name_of(x).unwrap()).is_none(), "{k} {s}");
    };
    for e in b.edges() { put('e', edge(mid(b, e)), EntityId::Edge(e)); }
    for v in b.vertices() { let p = b.vertex(v).unwrap().point; put('v', vertex([p.x, p.y, p.z]), EntityId::Vertex(v)); }
    for f in b.faces() {
        let m: Vec<[f64; 3]> = b.edges().filter(|e| b.edge_fins(*e).any(|n| b.loop_(b.fin(n).unwrap().loop_).unwrap().face == f)).map(|e| mid(b, e)).collect();
        put('f', face(&m), EntityId::Face(f));
    }
    t
}
fn sg(x: f64) -> &'static str { if x < 0.0 { "-" } else { "+" } }
/// A post and a box whose wall cuts it, reaching one side or both.
fn post(r: &mut Seeds) -> Option<(Body, Twins)> {
    let c = primitive::cylinder(OpKey(1), 0.02, 0.01, &Rigid::IDENTITY).unwrap().0;
    let w = r.of(&[-0.012, 0.003, 0.009, 0.0105, 0.014]);
    let (from, to) = [(-0.03, 0.03), (-0.03, 0.0), (0.0, 0.03)][r.next(3)];
    let k = primitive::block(OpKey(2), 0.06, to - from, 0.02, &Rigid::IDENTITY).unwrap().0;
    let b = boolean(OpKey(9), BooleanOp::Subtract, &c, &[Tool { key: ToolKey(1), body: &k, place: at(w, from, -0.005) }]).ok()?.0;
    let y = (0.0004 - w * w).sqrt();
    let t = collect(&b, |m| (near(m[0], w) && near(m[1].abs(), y)).then(|| sg(m[1]).into()),
        |p| (near(p[0], w) && near(p[1].abs(), y)).then(|| format!("{}{}", sg(p[1]), sg(p[2] - 0.005))), |_| None);
    Some((b, t))
}
/// A post with a spline wall, cut as the round one.
fn spline(r: &mut Seeds) -> Option<(Body, Twins)> {
    use ryukei::geom::{Curve2, Ellipse2, Frame2, Point2, Vector2};
    use ryukei::sweep::{extrude, Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile};
    let f = Frame2::new(Point2::ORIGIN, Vector2::new(1.0, 0.0), true).unwrap();
    let (s, _) = Curve2::Ellipse2(Ellipse2::new(f, 0.02, 0.015).unwrap()).to_nurbs([0.0, 2.0 * std::f64::consts::PI]).unwrap();
    let curve = Curve2::Nurbs2(std::sync::Arc::new(s));
    let [t0, t1] = curve.domain();
    let p = ValidProfile::new(Profile { frame: Frame::WORLD, loops: vec![Loop { key: LoopKey(1), segments: vec![Segment { key: SegmentKey(1), curve, t0, t1 }] }] }).unwrap();
    let c = extrude(OpKey(1), &p, Vector3::new(0.0, 0.0, 1.0), 0.0, 0.01).unwrap().0;
    let w = r.of(&[-0.012, 0.003, 0.009, 0.0105, 0.014]);
    let (from, to) = [(-0.03, 0.03), (-0.03, 0.0), (0.0, 0.03)][r.next(3)];
    let k = primitive::block(OpKey(2), 0.06, to - from, 0.02, &Rigid::IDENTITY).unwrap().0;
    let b = boolean(OpKey(9), BooleanOp::Subtract, &c, &[Tool { key: ToolKey(1), body: &k, place: at(w, from, -0.005) }]).ok()?.0;
    let y = 0.015 * (1.0 - w * w / 0.0004).sqrt();
    let n = |a: f64, b: f64| (a - b).abs() < 1e-5;
    let t = collect(&b, |m| (n(m[0], w) && n(m[1].abs(), y)).then(|| sg(m[1]).into()),
        |p| (n(p[0], w) && n(p[1].abs(), y)).then(|| format!("{}{}", sg(p[1]), sg(p[2] - 0.005))), |_| None);
    Some((b, t))
}
/// A torus cut by a wall along its axis, which leaves an oval on each side.
fn ring(r: &mut Seeds) -> Option<(Body, Twins)> {
    let c = primitive::torus(OpKey(1), 0.02, 0.004, &Rigid::IDENTITY).unwrap().0;
    let w = r.of(&[-0.012, 0.003, 0.009, 0.0105, 0.014]);
    let (from, to) = [(-0.03, 0.03), (-0.03, 0.0), (0.0, 0.03)][r.next(3)];
    let k = primitive::block(OpKey(2), 0.06, to - from, 0.02, &Rigid::IDENTITY).unwrap().0;
    let b = boolean(OpKey(9), BooleanOp::Subtract, &c, &[Tool { key: ToolKey(1), body: &k, place: at(w, from, -0.01) }]).ok()?.0;
    let t = collect(&b, |m| near(m[0], w).then(|| sg(m[1]).into()), |_| None, |_| None);
    Some((b, t))
}
/// A round bar and a round hole across it, from either side, through or not.
fn bar(r: &mut Seeds) -> Option<(Body, Twins)> {
    let c = primitive::cylinder(OpKey(1), 0.01, 0.1, &Rigid::IDENTITY).unwrap().0;
    let (x0, len) = [(-0.02, 0.04), (-0.02, 0.02), (-0.02, 0.023), (0.0, 0.02), (-0.003, 0.023)][r.next(5)];
    let z = r.of(&[0.03, 0.05, 0.06]);
    let h = primitive::cylinder(OpKey(2), r.of(&[0.002, 0.004, 0.006]), len, &Rigid::IDENTITY).unwrap().0;
    let b = boolean(OpKey(9), BooleanOp::Subtract, &c, &[Tool { key: ToolKey(1), body: &h, place: lying(x0, 0.0, z, Vector3::new(1.0, 0.0, 0.0)) }]).ok()?.0;
    let mut t = Twins::new();
    for e in b.edges() {
        // Rings where the hole breaks the bar's side.
        let [a, c] = b.edge(e).unwrap().interval;
        let p: Vec<Point3> = (0..8).map(|i| b.curve(b.edge(e).unwrap().curve).unwrap().point(a + (c - a) * i as f64 / 8.0)).collect();
        if p.iter().all(|p| near(p.x.hypot(p.y), 0.01) && p.z > 0.001 && p.z < 0.099) && p.iter().any(|q| (q.z - p[0].z).abs() > 1e-4) {
            t.insert(('e', sg(p[0].x).into()), b.name_of(EntityId::Edge(e)).unwrap());
        }
    }
    Some((b, t))
}
/// A block whose top a slot along y cuts, box or round, and one along x:
/// pieces of the top, of its front edge, and of the slot's rim.
fn block(r: &mut Seeds, round: bool) -> Option<(Body, Twins)> {
    let c = primitive::block(OpKey(1), 0.06, 0.04, 0.01, &Rigid::IDENTITY).unwrap().0;
    let (x, len) = (r.of(&[-0.1, 0.02, 0.03, 0.04]), r.of(&[0.02, 0.05]));
    let (y, far) = (r.of(&[-0.1, 0.012, 0.02, 0.028]), r.of(&[0.05, 0.08]));
    let k = if round { primitive::cylinder(OpKey(2), 0.003, len, &Rigid::IDENTITY) } else { primitive::block(OpKey(2), 0.006, len, 0.02, &Rigid::IDENTITY) }.unwrap().0;
    let l = if round { primitive::cylinder(OpKey(3), 0.002, far, &Rigid::IDENTITY) } else { primitive::block(OpKey(3), far, 0.004, 0.02, &Rigid::IDENTITY) }.unwrap().0;
    let pk = if round { lying(x, -0.005, 0.01, Vector3::new(0.0, 1.0, 0.0)) } else { at(x - 0.003, -0.005, 0.005) };
    let pl = if round { lying(-0.005, y, 0.01, Vector3::new(1.0, 0.0, 0.0)) } else { at(-0.005, y - 0.002, 0.005) };
    let b = boolean(OpKey(9), BooleanOp::Subtract, &c, &[Tool { key: ToolKey(1), body: &k, place: pk }, Tool { key: ToolKey(2), body: &l, place: pl }]).ok()?.0;
    let (cut_x, cut_y) = (x > 0.0, y > 0.0);
    let long = len > 0.045;
    let hw = 0.003; let hv = 0.002;
    let t = collect(&b, |m| {
        if !near(m[2], 0.01) { return None; }
        if cut_x && near(m[1], 0.0) && (m[0] - x).abs() > hw - 1e-9 { return Some(format!("front{}", sg(m[0] - x))); }
        if cut_y && near(m[0], 0.0) && (m[1] - y).abs() > hv - 1e-9 { return Some(format!("left{}", sg(m[1] - y))); }
        if cut_x && cut_y && near((m[0] - x).abs(), hw) && m[1] < 0.0399 && (long || m[1] < len - 0.0051) { return Some(format!("rim{}{}", sg(m[0] - x), sg(m[1] - y))); }
        None
    }, |p| {
        (cut_x && cut_y && near(p[2], 0.01) && near((p[0] - x).abs(), hw) && near((p[1] - y).abs(), hv)).then(|| format!("cross{}{}", sg(p[0] - x), sg(p[1] - y)))
    }, |m| {
        if !(m.iter().all(|m| near(m[2], 0.01)) && m.len() > 2) { return None; }
        // Which corners of the top it holds.
        let part = |cut: bool, i: usize, at: f64| if !cut { "" } else if m.iter().all(|m| m[i] < at) { "x<" } else if m.iter().all(|m| m[i] > at) { "x>" } else { "" };
        let s = format!("top {} {}", part(cut_x, 0, x), part(cut_y, 1, y));
        (s != "top  ").then_some(s)
    });
    Some((b, t))
}
#[test]
fn zz() {
    let n: usize = std::env::var("N").map_or(300, |v| v.parse().unwrap());
    for (name, k) in [("post", 0), ("bar", 1), ("spline post", 4), ("torus", 5), ("block, box slots", 2), ("block, round slots", 3)] {
        if std::env::var("ONLY").is_ok_and(|o| o != name) { continue; }
        let mut r = Seeds(0x2950 + k as u64);
        let mut c: BTreeMap<(char, &str), usize> = BTreeMap::new();
        let make = |r: &mut Seeds| match k { 0 => post(r), 1 => bar(r), 2 => block(r, false), 3 => block(r, true), 4 => spline(r), _ => ring(r) };
        for _ in 0..n {
            let (Some((ab, a)), Some((b, t))) = (make(&mut r), make(&mut r)) else { continue };
            let _ = &ab;
            for ((kind, which), n) in &a {
                let two = std::env::var("RYUKEI_NAMES").is_ok_and(|v| v == "2");
                let tied = two && if k == 5 { a.len() > 1 } else { zz_get(*n).is_some_and(|z| z.1 > 3) };
                let now = t.iter().find(|(_, m)| *m == n).map(|(k, _)| k);
                let there = t.contains_key(&(*kind, which.clone()));
                let what = match now {
                    _ if tied => "refused",
                    Some(x) if x.1 == *which => "right",
                    Some(_) => "JUMPED",
                    None if b.by_name(*n).is_some() => "on something else",
                    None if there => "lost though there",
                    None => "gone",
                };
                if what == "JUMPED" || what == "on something else" {
                    let was = ab.by_name(*n).map(|x| match x { EntityId::Edge(e) => format!("{:?}", mid(&ab, e)), _ => String::new() });
                    println!("X was {was:?} has {:?}", a.keys().filter(|k| k.0 == *kind).map(|k| &k.1).collect::<Vec<_>>());
                    let p = b.by_name(*n).map(|x| match x { EntityId::Edge(e) => format!("{:?}", mid(&b, e)), _ => String::new() });
                    println!("X {name} {kind} {which} -> {what} {now:?} {p:?} has {:?} desc {:?}", t.keys().filter(|k| k.0 == *kind).map(|k| &k.1).collect::<Vec<_>>(), zz_get(*n));
                }
                *c.entry((*kind, what)).or_default() += 1;
            }
        }
        println!("{name}: {c:?}");
    }
}
