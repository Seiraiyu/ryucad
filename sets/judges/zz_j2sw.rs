#[path = "turns/pm.rs"] mod pm; use pm::Pm as _;
#[path = "j2/mod.rs"] mod j2;
// the reviewer's probe: one box grazing a round solid, and a second tool that swallows it, or half of it, or stands clear
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::measure::{Entity, Properties, properties};
use ryukei::name::OpKey;
use ryukei::topo::Body;
use ryukei::{check, primitive};
fn vol(b: &Body) -> f64 { if b.faces().next().is_none() { return 0.0; } match properties(b, Entity::Body) { Ok(Properties::Body { volume, .. }) => volume.value(), _ => f64::NAN } }
fn go(o: BooleanOp, a: &Body, t: &[&Body]) -> Result<Body, String> { let tl: Vec<Tool> = t.iter().enumerate().map(|(j, b)| Tool { key: ToolKey(j as u128 + 1), body: b, place: Rigid::IDENTITY }).collect(); j2::jb(OpKey(99), o, a, &tl).map(|x| x.0).map_err(|x| format!("{x:?}").replace("InvalidBoolean(", "").chars().take(28).collect::<String>().replace(' ', "")) }
#[test]
fn rv2504c() {
    let part: usize = std::env::var("PART").ok().and_then(|s| s.parse().ok()).unwrap_or(0); let parts: usize = std::env::var("PARTS").ok().and_then(|s| s.parse().ok()).unwrap_or(1); let mut nth = 0usize;
    let r = 0.05f64; let i = Rigid::IDENTITY; let (s3, c3) = 0.3f64.psin_cos(); let (out, round, up) = (Vector3::new(c3, s3, 0.0), Vector3::new(-s3, c3, 0.0), Vector3::new(0.0, 0.0, 1.0));
    for kind in ["sphere", "cyl", "tor"] {
        let (a, n, p) = match kind { "sphere" => { let n = out * 0.4f64.pcos() + up * 0.4f64.psin(); (primitive::sphere(OpKey(1), r, &i), n, Point3::ORIGIN + n * r) } "cyl" => (primitive::cylinder(OpKey(1), r, 0.2, &Rigid::translation(up * -0.1)), out, Point3::ORIGIN + out * r), _ => { let n = out * 0.4f64.pcos() + up * 0.4f64.psin(); (primitive::torus(OpKey(1), r, 0.015, &i), n, Point3::ORIGIN + out * r + n * 0.015) } };
        let a = a.unwrap().0; let t = if kind == "tor" { n.cross(round) } else { round }; let u = n.cross(t);
        for (gn, sz) in [("slim", [0.0009, 0.011, 0.0065]), ("cube", [0.004, 0.004, 0.004])] { for phi in [0.3f64, 0.8] { for nm in [3.0, 7.0, 10.0, 13.0, 20.0, 30.0, 45.0] {
            let (x, z) = (n * phi.pcos() + u * phi.psin(), n * phi.psin() - u * phi.pcos()); let c0 = p + n * (nm * 1e-9) - x * sz[0] - z * sz[2]; let c = if z.cross(x).dot(t) < 0.0 { c0 + t * sz[1] } else { c0 };
            let g = primitive::block(OpKey(2), sz[0], sz[1], sz[2], &Rigid::from_frame(&Frame::new(c, z, x).unwrap())).unwrap().0;
            let mid = p + t * (sz[1] / 2.0);
            for (bn, w, sh) in [("swallow", 0.03, 0.0), ("ends", 0.03, 0.015), ("clear", 0.004, -0.02)] {
                nth += 1; if nth % parts != part { continue; }
                let o = mid + t * (sh - w / 2.0) - n * (w / 2.0) - u * (w / 2.0); let k = primitive::block(OpKey(3), w, w, w, &Rigid::from_frame(&Frame::new(o, u, n).unwrap())).unwrap().0;
                for (name, op) in [("sub", BooleanOp::Subtract), ("uni", BooleanOp::Unite), ("int", BooleanOp::Intersect)] {
                    let row = format!("RVC {kind} {gn} phi{phi} {nm}nm {bn} {name} / "); let one = |n: &str, t: &[&Body]| { let k = format!("{row}{n}"); if j2::wanted(&k) { j2::tag(k); let _ = go(op, &a, t); } }; one("alone", &[&g]); one("both", &[&g, &k]); one("other way", &[&k, &g]); continue; let alone = go(op, &a, &[&g]); let big = go(op, &a, &[&k]); let two = go(op, &a, &[&g, &k]); let owt = go(op, &a, &[&k, &g]);
                    let d = |x: &Result<Body, String>| match x { Ok(b) => { let (v, e) = (vol(b), check::check(b).len()); format!("ok f{} v{v:.9e}{}", b.faces().count(), if e > 0 { " CHECK" } else { "" }) } Err(e) => format!("ERR {e}") };
                    println!("RVC {kind} {gn} phi{phi} {nm}nm {bn} {name} | alone {} | big {} | both {} | other way {}", d(&alone), d(&big), d(&two), d(&owt));
                } } } } }
    }
}
