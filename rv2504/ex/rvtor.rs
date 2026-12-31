use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Point3, Rigid, UnitVector3, Vector3};
use ryukei::intersect::point_in_body;
use ryukei::measure::{Entity, Properties, properties};
use ryukei::name::OpKey;
use ryukei::{check, primitive};
use std::f64::consts::{FRAC_PI_2, PI};
#[test]
fn rvtor() {
    let i = Rigid::IDENTITY;
    let t = |x, y, z| Rigid::translation(Vector3::new(x, y, z));
    let a = primitive::torus(OpKey(1), 0.0125, 0.0125 * 0.25, &i).unwrap().0;
    let c1 = primitive::cylinder(OpKey(2), 0.021875000000000002, 0.01625, &t(-0.0078125, -0.015625, -0.008125).then_after(&Rigid::rotation(UnitVector3::Z, PI))).unwrap().0;
    let c2 = primitive::cylinder(OpKey(3), 0.0171875, 0.015625, &t(0.0023437500000000003, 0.01796875, 0.0015624999999999997).then_after(&Rigid::rotation(UnitVector3::X, FRAC_PI_2))).unwrap().0;
    let c3 = primitive::torus(OpKey(4), 0.004687500000000001, 0.004687500000000001 * 0.25, &t(-0.00625, -0.01171875, 0.003125).then_after(&Rigid::rotation(UnitVector3::Z, FRAC_PI_2))).unwrap().0;
    let tools = [&c1, &c2, &c3];
    let tl: Vec<Tool> = tools.iter().enumerate().map(|(j, b)| Tool { key: ToolKey(j as u128 + 1), body: b, place: i }).collect();
    let deep = Point3::new(-0.014742710238867045, 0.005124732399591897, -0.0003114961861375314);
    let near = Point3::new(-0.014743658185458234, 0.005124442230066649, -0.00030372820149391575);
    for (n, p) in [("deep", deep), ("near", near)] {
        println!("RV {n} of target {:?} tools {:?} {:?} {:?}", point_in_body(&a, p), point_in_body(&c1, p), point_in_body(&c2, p), point_in_body(&c3, p));
    }
    for (name, o) in [("subtract", BooleanOp::Subtract), ("intersect", BooleanOp::Intersect), ("unite", BooleanOp::Unite)] {
        match boolean(OpKey(99), o, &a, &tl) {
            Err(e) => println!("RV {name} ERR {e:?}"),
            Ok((c, _)) => {
                let v = match properties(&c, Entity::Body) { Ok(Properties::Body { volume, .. }) => format!("{volume:?}"), Err(e) => format!("{e:?}"), _ => String::new() };
                println!("RV {name} ok faces {} check {} volume {v} deep {:?} near {:?}", c.faces().count(), check::check(&c).len(), point_in_body(&c, deep), point_in_body(&c, near));
            }
        }
    }
}
