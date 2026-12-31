use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Rigid, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive;
#[test]
fn zz_2356() {
    let (r, h) = (0.1, 0.03);
    let one = std::env::var("ONE").is_ok();
    let cone = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap().0;
    for (l, x, z) in [
        (1.5, 77.2, 4.5),
        (2.4, 77.2, 3.6),
        (3.75, 47.2, 11.25),
        (3.0, 57.2, 9.0),
        (3.0, 77.2, 3.0),
        (4.8, 57.2, 7.2),
        (6.0, 47.2, 9.0),
        (6.0, 57.2, 6.0),
        (7.5, 47.2, 7.5f64),
    ] {
        if one && (l, x) != (2.4, 77.2) {
            continue;
        }
        let [w, d, l, x, y, z] = [2.8, 0.8, l, x, -0.16, z].map(|v: f64| v * 1e-3);
        let block = primitive::block(
            OpKey(2),
            w,
            d,
            l,
            &Rigid::translation(Vector3::new(x, y, z)),
        )
        .unwrap()
        .0;
        let slope = h / r;
        for (i, (cx, cy)) in [(x, y), (x + w, y), (x, y + d), (x + w, y + d)]
            .into_iter()
            .enumerate()
        {
            let up = z + l - h * (1.0 - cx.hypot(cy) / r);
            if up > -1e-6 {
                println!(
                    "  corner {i} up {:.1} nm, clear {:.1} nm",
                    up * 1e9,
                    up * 1e9 / (1.0 + slope * slope).sqrt()
                );
            }
        }
        // Volume of the block out of the cone, by strips across y.
        let n = 4000;
        let outside: f64 = (0..n)
            .map(|i| {
                let yy = y + d * (i as f64 + 0.5) / n as f64;
                let top = z + l;
                // Where the cone is as high as the lid, along x.
                let rho = r * (1.0 - top / h);
                let xc = (rho * rho - yy * yy).sqrt();
                let k = 200;
                if xc >= x + w {
                    0.0
                } else {
                    (0..k)
                        .map(|j| {
                            let xx = xc + (x + w - xc) * (j as f64 + 0.5) / k as f64;
                            (top - h * (1.0 - xx.hypot(yy) / r)) * (x + w - xc) / k as f64
                        })
                        .sum::<f64>()
                        * d
                        / n as f64
                }
            })
            .sum();
        println!("block {:.12e} out {:.6e}", w * d * l, outside);
        for op in [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Unite] {
            if one && op != BooleanOp::Intersect {
                continue;
            }
            match boolean(
                OpKey(9),
                op,
                &cone,
                &[Tool {
                    key: ToolKey(1),
                    body: &block,
                    place: Rigid::IDENTITY,
                }],
            ) {
                Err(e) => println!(
                    "{x} {z} {op:?}: {}",
                    format!("{e:?}").chars().take(230).collect::<String>()
                ),
                Ok((b, _)) => println!(
                    "{x} {z} {op:?}: faces {} edges {} vol {:.12e} out {:.6e} check {} {}",
                    b.faces().count(),
                    b.edges().count(),
                    {
                        let v = mass(&b, 1.0, &MassOptions::default())
                            .unwrap()
                            .volume
                            .value();
                        v
                    },
                    if op == BooleanOp::Intersect {
                        w * d * l
                            - mass(&b, 1.0, &MassOptions::default())
                                .unwrap()
                                .volume
                                .value()
                    } else {
                        0.0
                    },
                    check(&b).len(),
                    check_intersections(&b).len()
                ),
            }
        }
    }
}
#[test]
fn zz_2446() {
    let cone = primitive::cone(OpKey(1), 0.05, 0.25, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let block = primitive::block(
        OpKey(2),
        0.0014419288191657733,
        0.013262750989684581,
        0.025,
        &Rigid::translation(Vector3::new(
            0.02355807118083423,
            -0.004641962846389603,
            0.09999996520789205,
        )),
    )
    .unwrap()
    .0;
    for op in [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Unite] {
        let x = boolean(
            OpKey(9),
            op,
            &cone,
            &[Tool {
                key: ToolKey(1),
                body: &block,
                place: Rigid::IDENTITY,
            }],
        );
        println!(
            "2446 {op:?} {:?}",
            x.map(|b| (b.0.faces().count(), check_intersections(&b.0)))
        );
    }
}
