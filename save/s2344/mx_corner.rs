//! The near-touch sweep's 3,564 booleans, each result judged by points
//! that must lie in or out of it and by its shells, not by volume: a thin
//! corner left out is far below what the volume can tell.
//! P=<0..17> runs one of the 18 cells. Prints CASE <op> <name> <state>.
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Point3, Rigid, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::primitive;

#[test]
fn zz_corner() {
    let only: Option<usize> = std::env::var("P").ok().map(|p| p.parse().unwrap());
    let mut cell = 0;
    for (r, h) in [(0.05f64, 0.1f64), (0.1, 0.03), (0.01, 0.01), (0.01, 0.05), (0.01, 0.1), (0.02, 0.01)] {
        for (fx, w, d, off) in [(0.8f64, 0.0028f64, 0.0008f64, 0.2f64), (0.6, 0.002, 0.002, 0.5), (0.3, 0.003, 0.001, 0.35)] {
            cell += 1;
            if only.is_some_and(|p| p != cell - 1) { continue; }
            for outside in [false, true] {
                let top = h * (1.0 - fx);
                let l = 0.4 * top;
                let mut e = -130.0;
                while e <= 30.0 {
                    let ww = if outside { w } else { w.min(0.2 * fx * r) };
                    let o = Point3::new(if outside { fx * r } else { fx * r - ww }, -off * d, top - l + e * 1e-9);
                    let name = format!("r{r}h{h}x{fx}{}e{e}", if outside { "o" } else { "i" });
                    one(&name, r, h, [ww, d, l], o);
                    e += 5.0;
                }
            }
        }
    }
}

/// How far `p` lies out of the cone along its side's normal (its base is
/// far below every box here).
fn out(r: f64, h: f64, p: Point3) -> f64 {
    let rho = (p.x * p.x + p.y * p.y).sqrt();
    (p.z - h * (1.0 - rho / r)) / (1.0 + (h / r) * (h / r)).sqrt()
}

fn one(name: &str, r: f64, h: f64, [w, d, l]: [f64; 3], o: Point3) {
    let cone = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap().0;
    let block = primitive::block(OpKey(2), w, d, l, &Rigid::translation(Vector3::new(o.x, o.y, o.z))).unwrap().0;
    // Beside each corner of the block, inside it, a point as far from the
    // cone as from the corner's own faces allow: in the cone or out of it.
    let mut points: Vec<(Point3, bool)> = Vec::new();
    let mut proud: f64 = f64::MIN;
    for k in 0..8 {
        let [i, j, m] = [k & 1, k >> 1 & 1, k >> 2].map(|b| b as f64);
        let v = Point3::new(o.x + i * w, o.y + j * d, o.z + m * l);
        let away = out(r, h, v);
        proud = proud.max(away);
        if away.abs() < 5e-8 { continue; }
        // A step in along each side, a quarter of what the corner stands clear by.
        let s = (away.abs() / 4.0).min(w.min(d).min(l) / 4.0);
        let p = v + Vector3::new(s * (1.0 - 2.0 * i), s * (1.0 - 2.0 * j), s * (1.0 - 2.0 * m));
        if out(r, h, p) * away > 0.0 && out(r, h, p).abs() > 2e-8 { points.push((p, away < 0.0)); }
    }
    for op in [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Unite] {
        let state = match boolean(OpKey(100), op, &cone, &[Tool { key: ToolKey(1), body: &block, place: Rigid::IDENTITY }]) {
            Err(e) => format!("refused {}", format!("{e:?}").chars().skip(15).take(9).collect::<String>().trim()),
            Ok((x, _)) => {
                meshx(&format!("{op:?} {name}"), &x); let empty = x.faces().next().is_none();
                let (mut wrong, mut unsure) = (0, 0);
                for &(p, in_cone) in &points {
                    let want = match op { BooleanOp::Intersect => in_cone, BooleanOp::Subtract => false, BooleanOp::Unite => true };
                    match if empty { Ok(Inclusion::Outside) } else { point_in_body(&x, p) } {
                        Ok(Inclusion::Inside) => wrong += usize::from(!want),
                        Ok(Inclusion::Outside) => wrong += usize::from(want),
                        _ => unsure += 1,
                    }
                }
                // A block standing out of the cone opens its pocket: one shell.
                let closed = op == BooleanOp::Subtract && proud > 5e-8 && x.shells().count() > 1;
                if wrong > 0 || closed { format!("DROPPED {wrong} {}", closed as u8) }
                else if unsure > 0 { format!("unsure {unsure}/{}", points.len()) }
                else { format!("holds {}", points.len()) }
            }
        };
        println!("CASE {op:?} {name} {proud:.3e} {state}");
    }
}

#[allow(dead_code)]
fn meshx(key: &str, x: &ryukei::topo::Body) { let l = std::fs::read_to_string("/tmp/s2344/newlist").unwrap(); if !l.lines().any(|k| k == key) { return; }
 use ryukei::mesh::*; let f: Vec<_> = [1e-4, 1e-5, 2e-6].iter().map(|&c| tessellate(x, &MeshParams::new(c, 0.5)).map_or_else(|e| format!("{e:?}"), |m| if m.faults.is_empty() { "ok".into() } else { format!("{:?}", m.faults) })).collect();
 println!("MESHX {} {key} check {} cross {}", f.join(" "), ryukei::check::check(x).len(), ryukei::check::check_intersections(x).len()); }
