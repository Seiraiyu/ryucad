#![allow(warnings)]
#[path = "j2/mod.rs"]
mod j2;
// Boxes LO..HI um on spheres of 10 to 50 mm, an edge or corner near the surface: is the sphere lost, or the box's part?
use ryukei::boolean::{BooleanOp::*, Tool, ToolKey};
#[path = "turns/mod.rs"]
mod turns;
use ryukei::geom::*;
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::{check, math, primitive};
use ryukei_testkit::Lcg;
use turns::boolean;
#[test]
fn l2() {
    let g = |k: &str, d: u64| std::env::var(k).map_or(d, |x| x.parse().unwrap());
    let (part, parts, n, lo, hi, dmax) = (
        g("PART", 0),
        g("PARTS", 5),
        g("N", 1 << 40),
        g("LO", 50) as f64 * 1e-6,
        g("HI", 10000) as f64 * 1e-6,
        g("DNM", 3000) as f64 * 1e-9,
    );
    let kinds = g("KIND", 9);
    let bk = g("BODY", 0);
    let id = Rigid::IDENTITY;
    let t0 = std::time::Instant::now();
    let secs = g("SECS", 50);
    let mut tried = std::collections::BTreeMap::<(u64, i32), [u64; 4]>::new();
    let only = g("ONLY", u64::MAX);
    let mut seed = part;
    while seed < n {
        if only != u64::MAX {
            seed = only;
        } else if t0.elapsed().as_secs() > secs {
            break;
        }
        let mut rng = Lcg::new(seed * 7919 + 5);
        let mut u = || (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        let kind = if kinds < 9 { kinds } else { seed / parts % 4 };
        let r = 0.01 + 0.04 * u();
        let w = lo * math::exp(u() * math::ln(hi / lo));
        let s = [w * (0.5 + u()), w * (0.5 + u()), w * (0.5 + u())];
        let d = dmax * u() * u() * if u() < 0.35 { -1.0 } else { 1.0 };
        let nn = {
            let z = 2.0 * u() - 1.0;
            let a = 6.283185307179586 * u();
            let q = (1.0 - z * z).sqrt();
            Vector3::new(q * math::cos(a), q * math::sin(a), z)
        };
        let mut sf = Point3::ORIGIN + nn * r;
        let mut nn = nn;
        let mut ax = Vector3::new(0.0, 0.0, 1.0);
        if bk > 0 {
            let (q, k) = (6.283185307179586 * u(), 0.2 + 0.6 * u());
            let e = Vector3::new(math::cos(q), math::sin(q), 0.0);
            let rd = Vector3::new(-e.y, e.x, 0.0);
            if bk == 1 {
                nn = e;
                sf = Point3::ORIGIN + e * r + ax * (4.0 * r * k);
            } else if bk == 2 {
                let w = 6.283185307179586 * u();
                nn = e * math::cos(w) + ax * math::sin(w);
                sf = Point3::ORIGIN + e * r + nn * (0.3 * r);
                ax = rd;
            } else {
                let l = 5f64.sqrt();
                nn = e * (2.0 / l) + ax * (1.0 / l);
                sf = Point3::ORIGIN + e * (r * (1.0 - k)) + ax * (2.0 * r * k);
                ax = ax * (2.0 / l) - e * (1.0 / l);
            }
        }
        let o = if nn.z.abs() < 0.7 {
            Vector3::new(0.0, 0.0, 1.0)
        } else {
            Vector3::new(1.0, 0.0, 0.0)
        };
        let t1 = nn.cross(o);
        let t1 = t1 * (1.0 / t1.length());
        let t2 = nn.cross(t1);
        let a = 6.283185307179586 * u();
        let t = t1 * math::cos(a) + t2 * math::sin(a);
        let v = nn.cross(t);
        // x and z the outward normals at the edge; the edge runs along t (tilted for kind 1), its point at `along`
        let t = if bk > 0 && (kind == 2 || u() < 0.4) {
            ax
        } else {
            t
        };
        let v = nn.cross(t);
        let phi = if kind == 2 { 0.0 } else { 0.05 + 1.47 * u() };
        let tilt = match kind {
            0 => 0.0,
            1 => 1.4 * (u() - 0.5),
            3 => 0.02 * (u() - 0.5),
            _ => 0.0,
        };
        let t = t * math::cos(tilt) + nn * math::sin(tilt);
        let m = v.cross(t);
        let m = if m.dot(nn) < 0.0 { m * -1.0 } else { m };
        let x = m * math::cos(phi) + v * math::sin(phi);
        let z = m * math::sin(phi) - v * math::cos(phi);
        let along = match kind {
            0 | 3 => u(),
            1 => 0.0,
            _ => 0.5,
        };
        let at = sf + nn * d;
        let y = z.cross(x);
        let along = if y.dot(t) > 0.0 { along } else { 1.0 - along };
        // kind 2: a post square to the sphere, its lid's four corners all d out
        let c = if kind == 2 && bk > 0 {
            let rr = if bk == 2 {
                0.3 * r
            } else if bk == 3 {
                (sf.x.hypot(sf.y)) * 5f64.sqrt() / 2.0
            } else {
                r
            };
            at - x * (s[2] + s[0] * s[0] / (8.0 * rr)) - y * (s[1] / 2.0) - z * (s[0] / 2.0)
        } else if kind == 2 {
            let h2 = (s[0] * s[0] + s[1] * s[1]) / 4.0;
            let hh = ((r + d) * (r + d) - h2).sqrt();
            Point3::ORIGIN + x * (hh - s[2]) - y * (s[1] / 2.0) - z * (s[0] / 2.0)
        } else {
            at - x * s[0] - z * s[2] - y * (s[1] * along)
        };
        let s = if kind == 2 { [s[2], s[1], s[0]] } else { s };
        let Ok(f) = Frame::new(c, z, x) else {
            seed += parts;
            continue;
        };
        let p = Rigid::from_frame(&f);
        let a = match bk {
            0 => primitive::sphere(OpKey(1), r, &id).unwrap().0,
            1 => primitive::cylinder(OpKey(1), r, 4.0 * r, &id).unwrap().0,
            2 => primitive::torus(OpKey(1), r, 0.3 * r, &id).unwrap().0,
            _ => primitive::cone(OpKey(1), r, 2.0 * r, &id).unwrap().0,
        };
        let sd = move |p: Point3| {
            let q = p.x.hypot(p.y);
            match bk {
                0 => (p - Point3::ORIGIN).length() - r,
                1 => (q - r).max(-p.z).max(p.z - 4.0 * r),
                2 => (q - r).hypot(p.z) - 0.3 * r,
                _ => ((q + p.z / 2.0 - r) * 2.0 / 5f64.sqrt()).max(-p.z),
            }
        };
        let b = primitive::block(OpKey(2), s[0], s[1], s[2], &id).unwrap().0;
        let out = (0..8)
            .map(|i| {
                sd(p.apply_point(Point3::new(
                    if i & 1 > 0 { s[0] } else { 0.0 },
                    if i & 2 > 0 { s[1] } else { 0.0 },
                    if i & 4 > 0 { s[2] } else { 0.0 },
                )))
            })
            .fold(-1.0, f64::max);
        let cc = p.apply_point(Point3::new(s[0] / 2.0, s[1] / 2.0, s[2] / 2.0)) - Point3::ORIGIN;
        let far = match bk {
            0 => Point3::ORIGIN + cc * (-0.5 * r / cc.length()),
            1 => Point3::new(
                -cc.x * 0.5,
                -cc.y * 0.5,
                if cc.z > 2.0 * r { 0.3 * r } else { 3.7 * r },
            ),
            2 => {
                let q = cc.x.hypot(cc.y);
                Point3::new(-cc.x * r / q, -cc.y * r / q, 0.0)
            }
            _ => {
                let q = cc.x.hypot(cc.y);
                Point3::new(-cc.x * 0.7 * r / q, -cc.y * 0.7 * r / q, 0.2 * r)
            }
        };
        let bare = [1, 3, 1, 2][bk as usize];
        let bin = (s[0].max(s[1]).max(s[2]) * 1e6).log2() as i32;
        let e = tried.entry((kind, bin)).or_default();
        e[0] += 1;
        for (n, op) in [("S", Subtract), ("I", Intersect), ("U", Unite)] {
            match {
                j2::tag(format!("L{seed} {n}"));
                j2::jb(
                    OpKey(9),
                    op,
                    &a,
                    &[Tool {
                        key: ToolKey(1),
                        body: &b,
                        place: p,
                    }],
                )
            } {
                Err(x) => {
                    e[1] += 1;
                    if only != u64::MAX {
                        println!("L2 {seed}{n} {x:?}");
                    }
                }
                Ok((x, _)) => {
                    let nf = x.faces().count();
                    let is = nf > 0 && matches!(point_in_body(&x, far), Ok(Inclusion::Inside));
                    let what = if is == (n == "I") {
                        e[2] += 1;
                        "SPHERE"
                    } else if (n == "U" && nf == bare || n == "I" && nf == 6) && out > 2e-8
                        || (n == "S" && nf == bare || nf == 0)
                    {
                        e[3] += 1;
                        "part"
                    } else {
                        ""
                    };
                    if !what.is_empty() || only != u64::MAX {
                        println!(
                            "L2 {seed}{n} k{kind} r{r:?} s{s:?} b{bk} d{:.1}nm out{:.1}nm f{nf} {what}",
                            d * 1e9,
                            out * 1e9
                        );
                        if only != u64::MAX {
                            println!(
                                "  c {c:?} x {x:?} z {z:?} chk{}",
                                check::check(&a).len(),
                                x = p.apply_vector(Vector3::new(1., 0., 0.))
                            );
                        }
                    }
                }
            }
        }
        if only != u64::MAX {
            break;
        }
        seed += parts;
    }
    for (k, v) in tried {
        println!(
            "L2N k{} 2^{}um tried {} refused {} SPHERE {} part {}",
            k.0, k.1, v[0], v[1], v[2], v[3]
        );
    }
}
