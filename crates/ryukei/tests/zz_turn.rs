use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::name::OpKey;
use ryukei::primitive;
use rayon::prelude::*;
#[test]
fn turns() {
    let (big, r) = (0.051096800203035767, 0.0012068676585803445);
    let (base, tall, len) = (3.0 * big, 2.25 * big, 6.0 * big);
    let down = Vector3::new(0.0, 0.0, -1.5 * big);
    let cone = primitive::cone(OpKey(1), base, tall, &Rigid::translation(down)).unwrap().0;
    let middle = Rigid::translation(Vector3::new(0.0, 0.0, -len / 2.0));
    let rod = primitive::cylinder(OpKey(5), r, len, &middle).unwrap().0;
    let z = Vector3::new(0.7745661839611685, 0.25514226217125574, -0.5787483500779657);
    let x0 = Vector3::new(-0.6324928668877091, 0.31245343421761507, -0.7087493384700865);
    let y0 = z.cross(x0);
    let out: Vec<String> = (0..360).into_par_iter().map(|i| {
        let (s, c) = ryukei::math::sin_cos((i as f64).to_radians());
        let place = Rigid::from_frame(&Frame::new(Point3::new(big, 0.0, 0.0), z, x0 * c + y0 * s).unwrap());
        let mut l = format!("{i}");
        for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
            let t = Tool { key: ToolKey(1), body: &rod, place };
            l += &match boolean(OpKey(100), op, &cone, &[t]) {
                Err(e) => format!(" {}", format!("{e:?}").chars().take(24).collect::<String>().replace(' ', "")),
                Ok((b, _)) => { let f = b.faces().count(); if op == BooleanOp::Subtract && f == 2 { " LOST".into() } else { format!(" f{f}") } }
            };
        }
        l
    }).collect();
    for l in out { println!("TURN {l}"); }
}
