#![allow(warnings)]
// Two judges of a boolean's body: point_in_body, and the winding number of a fine mesh, against where a point lies by
// the operands' own surfaces (each operand convex, or one closed face). TAG names the row; J2LIST holds the rows wanted.
use ryukei::boolean::{BooleanOp, Tool, boolean};
use ryukei::geom::*;
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::topo::{Body, Sense};
use ryukei_testkit::Lcg;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::OnceLock;
thread_local! { static TAG: RefCell<String> = RefCell::new(String::new()); }
static LIST: OnceLock<HashSet<String>> = OnceLock::new();
pub fn tag(s: String) {
    TAG.with(|t| *t.borrow_mut() = s);
}
pub fn wanted(s: &str) -> bool {
    LIST.get_or_init(|| {
        std::fs::read_to_string(std::env::var("J2LIST").unwrap())
            .unwrap()
            .lines()
            .map(|l| l.to_string())
            .collect()
    })
    .contains(s)
}
/// How far outside the operand (negative: inside), by its faces' surfaces.
pub struct Op {
    b: Body,
    inv: Rigid,
    apex: Option<(Point3, Vector3)>,
}
impl Op {
    pub fn new(b: &Body, place: &Rigid) -> Op {
        let planes: Vec<Vector3> = b
            .faces()
            .filter_map(|f| {
                let f = b.face(f).unwrap();
                let s = b.surface(f.surface).unwrap();
                matches!(s, Surface::Plane(_)).then(|| out(b, f.surface, f.sense, Point3::ORIGIN))
            })
            .collect();
        let cone = b.faces().any(|f| {
            matches!(
                b.surface(b.face(f).unwrap().surface).unwrap(),
                Surface::Cone(_)
            )
        });
        // a whole cone: its apex is the vertex farthest from the base
        let apex = (cone && planes.len() == 1).then(|| {
            let n = planes[0];
            let v = b
                .vertices()
                .map(|v| b.vertex(v).unwrap().point)
                .min_by(|p, q| {
                    (*p - Point3::ORIGIN)
                        .dot(n)
                        .total_cmp(&(*q - Point3::ORIGIN).dot(n))
                })
                .unwrap();
            (v, n)
        });
        Op {
            b: b.clone(),
            inv: place.inverse(),
            apex,
        }
    }
    pub fn d(&self, p: Point3) -> f64 {
        let p = self.inv.apply_point(p);
        if self.b.faces().count() > 6 && std::env::var("CONC").is_ok() {
            let near = self
                .b
                .faces()
                .map(|f| {
                    self.b
                        .surface(self.b.face(f).unwrap().surface)
                        .unwrap()
                        .project(p)
                        .distance
                })
                .fold(f64::MAX, f64::min);
            return match point_in_body(&self.b, p) {
                Ok(Inclusion::Inside) => -near,
                Ok(Inclusion::Outside) => near,
                _ => 0.0,
            };
        }
        if let Some((a, n)) = self.apex {
            let h = (p - a).dot(n);
            if h < 0.0 {
                return (p - a).length();
            }
        }
        self.b
            .faces()
            .map(|f| {
                let f = self.b.face(f).unwrap();
                let s = self.b.surface(f.surface).unwrap();
                let q = s.project(p);
                let n = out(&self.b, f.surface, f.sense, p);
                if (p - q.point).dot(n) < 0.0 {
                    -q.distance
                } else {
                    q.distance
                }
            })
            .fold(f64::MIN, f64::max)
    }
}
fn out(b: &Body, s: ryukei::topo::SurfaceId, sense: Sense, p: Point3) -> Vector3 {
    let s = b.surface(s).unwrap();
    let (u, v) = s.project(p).param;
    let n = s.normal(u, v).map_or(Vector3::new(0., 0., 1.), |n| n.get());
    if sense == Sense::Forward { n } else { n * -1.0 }
}
fn cr(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dt(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn jb(
    key: OpKey,
    op: BooleanOp,
    a: &Body,
    tools: &[Tool],
) -> Result<(Body, ryukei::name::Journal), ryukei::Error> {
    let got = boolean(key, op, a, tools);
    let tag = TAG.with(|t| t.replace(String::new()));
    if !tag.is_empty() && std::env::var("J2ALL").is_ok() {
        println!(
            "H {tag} {}",
            match &got {
                Ok((x, _)) => format!(
                    "f{} {:016x}",
                    x.faces().count(),
                    format!("{x:?}")
                        .bytes()
                        .fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64)
                            .wrapping_mul(0x100000001b3))
                ),
                Err(_) => "refused".into(),
            }
        );
        return got;
    }
    if tag.is_empty() || !wanted(&tag) {
        return got;
    }
    match &got {
        Err(_) => println!("J2 {tag} | refused"),
        Ok((x, _)) => {
            if std::env::var("FACES").is_ok() {
                sides(&tag, x);
                let v = |b: &Body| {
                    ryukei::measure::mass(
                        b,
                        1.0,
                        &ryukei::measure::MassOptions {
                            chord: Some(1e-2),
                            ..Default::default()
                        },
                    )
                    .unwrap()
                    .volume
                    .value()
                };
                println!(
                    "V {tag} {:e} target {:e} tool {:e}",
                    v(x),
                    v(a),
                    v(tools[0].body)
                );
            } else {
                println!("J2 {tag} | {}", judge(&tag, x, op, a, tools))
            }
        }
    }
    got
}
pub fn judge(tag: &str, x: &Body, op: BooleanOp, a: &Body, tools: &[Tool]) -> String {
    let ta = Op::new(a, &Rigid::IDENTITY);
    let tt: Vec<Op> = tools.iter().map(|t| Op::new(t.body, &t.place)).collect();
    let empty = x.faces().next().is_none();
    let mut g = Lcg::new(4242);
    let mut u = move || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
    let vs: Vec<Vec<Point3>> = tools
        .iter()
        .map(|t| {
            let v: Vec<Point3> = t
                .body
                .vertices()
                .map(|v| t.place.apply_point(t.body.vertex(v).unwrap().point))
                .collect();
            if v.len() >= 4 {
                v
            } else {
                let b = t
                    .body
                    .faces()
                    .map(|f| ryukei::intersect::face_box(t.body, f))
                    .reduce(|a, b| a.union(&b))
                    .unwrap();
                (0..8)
                    .map(|k| {
                        t.place.apply_point(Point3::new(
                            if k & 1 == 0 { b.min().x } else { b.max().x },
                            if k & 2 == 0 { b.min().y } else { b.max().y },
                            if k & 4 == 0 { b.min().z } else { b.max().z },
                        ))
                    })
                    .collect()
            }
        })
        .collect();
    let size = |i: usize| {
        let v = &vs[i];
        v.iter().map(|p| (*p - v[0]).length()).fold(0.0, f64::max)
    };
    let least = (0..vs.len()).map(size).fold(f64::INFINITY, f64::min);
    let ab = a
        .faces()
        .map(|f| ryukei::intersect::face_box(a, f))
        .reduce(|a, b| a.union(&b))
        .unwrap();
    let al = (ab.max() - ab.min()).length();
    let chord = std::env::var("CHORD").map_or((2e-4 * least).max(5e-6 * al).max(1e-7), |c| {
        c.parse::<f64>().unwrap()
    });
    let extra = extra(tag);
    let own = extra.len();
    let mut extra = extra;
    extra.extend(aimed(&ta, &tt));
    let mesh = if empty {
        None
    } else {
        ryukei::mesh::tessellate(x, &ryukei::mesh::MeshParams::new(chord, 0.5)).ok()
    };
    let faults = mesh.as_ref().map_or(0, |m| m.faults.len());
    let tris: Vec<[Point3; 3]> = mesh.as_ref().map_or(vec![], |m| {
        m.welded_triangles()
            .map(|t| t.map(|i| m.positions[i as usize]))
            .collect()
    });
    let wind = |p: Point3| {
        tris.iter()
            .map(|t| {
                let [a, b, c] = t.map(|q| [q.x - p.x, q.y - p.y, q.z - p.z]);
                let (la, lb, lc) = (dt(a, a).sqrt(), dt(b, b).sqrt(), dt(c, c).sqrt());
                2.0 * dt(a, cr(b, c))
                    .atan2(la * lb * lc + dt(a, b) * lc + dt(b, c) * la + dt(c, a) * lb)
            })
            .sum::<f64>()
            / (4.0 * std::f64::consts::PI)
    };
    let (
        mut good,
        mut pw,
        mut asked,
        mut both,
        mut pib_only,
        mut mesh_only,
        mut close,
        mut deep,
        mut eg,
        mut aim,
    ) = (0, 0, 0, 0, 0, 0, 0, 0.0f64, String::new(), 0);
    let strewn = std::env::var("POINTS").map_or(4000, |x| x.parse::<usize>().unwrap());
    for k in 0..strewn + extra.len() {
        let i = (u() * vs.len() as f64) as usize;
        let v = &vs[i];
        let c = {
            let s: Vector3 = v
                .iter()
                .fold(Vector3::new(0., 0., 0.), |s, p| s + (*p - Point3::ORIGIN));
            Point3::ORIGIN + s * (1.0 / v.len() as f64)
        };
        let r = Vector3::new(2. * u() - 1., 2. * u() - 1., 2. * u() - 1.);
        // in or about the tool (a mix of its corners), beside one of its corners, or beside the target's side
        let mix = {
            let w: Vec<f64> = v.iter().map(|_| -(u().max(1e-300)).ln()).collect();
            let t: f64 = w.iter().sum();
            let s = v
                .iter()
                .zip(&w)
                .fold(Vector3::new(0., 0., 0.), |s, (p, w)| {
                    s + (*p - Point3::ORIGIN) * (w / t)
                });
            c + ((Point3::ORIGIN + s) - c) * 2.2
        };
        let far = size(i);
        let small = far * 10f64.powf(-5.0 * u());
        let p = if k >= strewn {
            extra[k - strewn]
        } else {
            match k % 4 {
                0 => mix,
                1 => v[(u() * v.len() as f64) as usize] + r * small,
                2 => {
                    let q = mix;
                    let f = a
                        .faces()
                        .map(|f| a.surface(a.face(f).unwrap().surface).unwrap().project(q))
                        .min_by(|x, y| x.distance.total_cmp(&y.distance))
                        .unwrap();
                    f.point + r * small
                }
                _ => {
                    let (p, q) = (
                        v[(u() * v.len() as f64) as usize],
                        v[(u() * v.len() as f64) as usize],
                    );
                    p + (q - p) * u() + r * small
                }
            }
        };
        let ds = ta.d(p);
        let dts: Vec<f64> = tt.iter().map(|t| t.d(p)).collect();
        let _ = ();
        let near = dts.iter().fold(ds.abs(), |m, d| m.min(d.abs()));
        if near < 2e-8 {
            continue;
        }
        let (is, any) = (ds < 0.0, dts.iter().any(|&d| d < 0.0));
        let should = match op {
            BooleanOp::Subtract => is && !any,
            BooleanOp::Intersect => is && any,
            _ => is || any,
        };
        let y = if empty {
            false
        } else {
            match point_in_body(x, p) {
                Ok(Inclusion::Inside) => true,
                Ok(Inclusion::Outside) => false,
                _ => continue,
            }
        };
        good += 1;
        let bad = y != should;
        if bad {
            pw += 1;
            if k >= strewn + own {
                aim += 1;
            }
        }
        if empty {
            if bad {
                both += 1;
                if near > deep {
                    deep = near;
                }
            }
            continue;
        }
        if tris.is_empty() {
            if bad && near > deep {
                deep = near;
            }
            continue;
        }
        if near < std::env::var("NEARK").map_or(1.2, |k| k.parse::<f64>().unwrap()) * chord {
            if bad {
                close += 1;
                if eg.is_empty() {
                    eg = format!("close {:?} {:?} {:?} near {near:.1e}", p.x, p.y, p.z);
                }
            }
            continue;
        }
        if (bad && asked < 40) || (!bad && (good % 30 == 0 || (strewn..strewn + own).contains(&k)))
        {
            if bad {
                asked += 1;
                if std::env::var("SHOW").is_ok() {
                    println!(
                        "  P {tag} {:?} {:?} {:?} near {near:.1e} body {y} should {should} wind {:.4}",
                        p.x,
                        p.y,
                        p.z,
                        wind(p)
                    );
                }
            }
            let m = wind(p) > 0.5;
            match (bad, m != should) {
                (true, true) => {
                    both += 1;
                    if near > deep {
                        deep = near;
                        eg = format!("{:?} {:?} {:?}", p.x, p.y, p.z);
                    }
                }
                (true, false) => pib_only += 1,
                (false, true) => {
                    mesh_only += 1;
                    if eg.is_empty() {
                        eg = format!(
                            "mesh-only {:?} {:?} {:?} near {near:.1e} w {:.3}",
                            p.x,
                            p.y,
                            p.z,
                            wind(p)
                        );
                    }
                }
                _ => {}
            }
        }
    }
    let verdict = if both > 0 {
        "WRONG"
    } else if !empty && tris.is_empty() {
        if pw > 0 {
            "WRONG-NOMESH"
        } else {
            "RIGHT-NOMESH"
        }
    } else if pw > 0 || mesh_only > 0 || faults > 0 {
        "LOOK"
    } else {
        "RIGHT"
    };
    let faces = ryukei::check::check(x).len();
    let ci = if empty {
        0
    } else {
        ryukei::check::check_intersections(x).len()
    };
    format!(
        "{verdict} f{} pib-wrong {pw}/{good} aimed {aim} both {both} pib-only {pib_only} mesh-only {mesh_only} close {close} chord {chord:.1e} deep {deep:.1e} meshfaults {faults} check {faces} selfx {ci} tris {} | {eg}",
        x.faces().count(),
        tris.len()
    )
}

/// Points about where the surfaces meet, found from the operands alone (`$AIMED` of them, 6,000). Three in four go to where
/// two tools' surfaces and the target's all meet: from such a point a step along, back onto two of the three surfaces, and a
/// little off them, both at every scale. The rest go about where the target's surface meets one tool's. Points strewn over a
/// whole body miss a thin piece lost there: seed 84319 of `mt` lost 3 mm3 past 4,000 of them (#2760).
fn aimed(ta: &Op, tt: &[Op]) -> Vec<Point3> {
    let want: usize = std::env::var("AIMED").map_or(6000, |x| x.parse().unwrap());
    let mut g = Lcg::new(8713);
    let mut u = move || (g.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
    let span = |o: &Op| {
        let b =
            o.b.faces()
                .map(|f| ryukei::intersect::face_box(&o.b, f))
                .reduce(|a, b| a.union(&b))
                .unwrap();
        (b.min(), b.max())
    };
    let long = |o: &Op| {
        let (a, b) = span(o);
        (b - a).length()
    };
    // onto all of a set's surfaces at once (Newton's step of least length): one after another hardly moves where they cross at a shallow angle
    let onto = |set: &[&Op], mut p: Point3, small: f64| -> Option<Point3> {
        for _ in 0..40 {
            let ds: Vec<f64> = set.iter().map(|o| o.d(p)).collect();
            if ds.iter().all(|d| d.abs() < 1e-9) {
                return Some(p);
            }
            let h = (1e-5 * small).max(1e-9);
            let gr: Vec<Vector3> = set
                .iter()
                .map(|o| {
                    Vector3::new(
                        o.d(p + Vector3::new(h, 0., 0.)) - o.d(p - Vector3::new(h, 0., 0.)),
                        o.d(p + Vector3::new(0., h, 0.)) - o.d(p - Vector3::new(0., h, 0.)),
                        o.d(p + Vector3::new(0., 0., h)) - o.d(p - Vector3::new(0., 0., h)),
                    ) * (0.5 / h)
                })
                .collect();
            let n = set.len();
            let mut m: Vec<Vec<f64>> = (0..n)
                .map(|i| {
                    (0..n)
                        .map(|j| gr[i].dot(gr[j]) + if i == j { 1e-9 } else { 0.0 })
                        .chain([ds[i]])
                        .collect()
                })
                .collect();
            for i in 0..n {
                for j in 0..n {
                    if j != i {
                        let f = m[j][i] / m[i][i];
                        for k in i..=n {
                            m[j][k] -= f * m[i][k];
                        }
                    }
                }
            }
            let step = (0..n).fold(Vector3::new(0., 0., 0.), |s, i| {
                s + gr[i] * (m[i][n] / m[i][i])
            });
            let l = step.length();
            if !l.is_finite() {
                return None;
            }
            p = p - step * (0.3 * small / l.max(0.3 * small));
        }
        None
    };
    let mut sets: Vec<Vec<&Op>> = tt.iter().map(|t| vec![ta, t]).collect();
    for i in 0..tt.len() {
        for j in 0..i {
            sets.push(vec![ta, &tt[i], &tt[j]]);
        }
    }
    let mut found: Vec<(Vec<&Op>, f64, Vec<Point3>)> = vec![];
    for set in sets {
        let least = *set[1..]
            .iter()
            .min_by(|a, b| long(a).total_cmp(&long(b)))
            .unwrap();
        let small = long(least).min(long(ta));
        let (lo, hi) = span(least);
        let back = least.inv.inverse();
        let mut seeds = vec![];
        for _ in 0..300 {
            let q = lo
                + Vector3::new(
                    (hi.x - lo.x) * (1.2 * u() - 0.1),
                    (hi.y - lo.y) * (1.2 * u() - 0.1),
                    (hi.z - lo.z) * (1.2 * u() - 0.1),
                );
            seeds.extend(onto(&set, back.apply_point(q), small));
            if seeds.len() >= 100 {
                break;
            }
        }
        if !seeds.is_empty() {
            found.push((set, small, seeds));
        }
    }
    let threes = found.iter().filter(|f| f.0.len() == 3).count();
    let twos = found.len() - threes;
    let mut out = vec![];
    for (set, small, seeds) in &found {
        let each = if set.len() == 2 {
            want / if threes > 0 { 4 } else { 1 } / twos
        } else {
            want * 3 / 4 / threes
        };
        for k in 0..each {
            let mut r = |l: f64| Vector3::new(2. * u() - 1., 2. * u() - 1., 2. * u() - 1.) * l;
            let mut p = seeds[k % seeds.len()];
            let (along, off) = {
                let t = r(1.0);
                (10f64.powf(-2.0 + 1.5 * t.x), 10f64.powf(-3.25 + 1.75 * t.y))
            };
            if set.len() == 3 {
                let two: Vec<&Op> = (0..3)
                    .filter(|i| *i != (k / seeds.len()) % 3)
                    .map(|i| set[i])
                    .collect();
                let Some(q) = onto(&two, p + r(along * small), *small) else {
                    continue;
                };
                p = q;
            }
            out.push(p + r(off * small));
        }
    }
    out
}

/// Points of its own a row has in $J2PTS: lines of "key|x y z".
fn extra(tag: &str) -> Vec<Point3> {
    std::env::var("J2PTS").ok().map_or(vec![], |f| {
        std::fs::read_to_string(f)
            .unwrap()
            .lines()
            .filter_map(|l| {
                let (k, p) = l.split_once('|')?;
                (k == tag).then(|| {
                    let w: Vec<f64> = p.split_whitespace().map(|x| x.parse().unwrap()).collect();
                    Point3::new(w[0], w[1], w[2])
                })
            })
            .collect()
    })
}

pub fn sides(tag: &str, x: &Body) {
    for f in x.faces() {
        let fc = x.face(f).unwrap();
        let s = x.surface(fc.surface).unwrap();
        let mut ar = Vector3::new(0., 0., 0.);
        let (mut n, mut fins) = (None, 0);
        let mut lens = vec![];
        for l in x.face_loops(f) {
            for fi in x.loop_fins(l) {
                fins += 1;
                let fin = x.fin(fi).unwrap();
                let e = x.edge(fin.edge).unwrap();
                let c = x.curve(e.curve).unwrap();
                let k = 256;
                let at = |i: usize| {
                    let w = i as f64 / k as f64;
                    let w = if fin.sense == Sense::Forward {
                        w
                    } else {
                        1.0 - w
                    };
                    c.point(e.interval[0] + (e.interval[1] - e.interval[0]) * w)
                };
                let o = *n.get_or_insert(at(0));
                let mut len = 0.0;
                for i in 0..k {
                    let (p, q) = (at(i), at(i + 1));
                    ar = ar + (p - o).cross(q - o) * 0.5;
                    len += (q - p).length();
                }
                lens.push(format!("{len:.2e}"));
            }
        }
        if matches!(s, Surface::Plane(_)) {
            let m = out(x, fc.surface, fc.sense, n.unwrap());
            println!(
                "F {tag} plane out {:.4} {:.4} {:.4} area {:.3e} of {:.3e} fins {fins} {lens:?}",
                m.x,
                m.y,
                m.z,
                ar.dot(m),
                ar.length()
            );
        } else {
            println!(
                "F {tag} curved loops {} fins {fins} {lens:?}",
                x.face_loops(f).count()
            );
        }
    }
}
