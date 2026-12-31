use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Rigid, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive;
#[test]
fn zz_rev() {
    let c = primitive::cone(OpKey(1), 0.002, 0.02, &Rigid::IDENTITY).unwrap().0;
    let s = [0.00008391084594996557, 0.0009941680433731101, 0.009000000000000001];
    let at = Rigid::translation(Vector3::new(0.0009160891540500345, -0.00034795881518058855, 0.000999970481378055));
    let b = primitive::block(OpKey(2), s[0], s[1], s[2], &at).unwrap().0;
    println!("R cone {:e} box {:e}", mass(&c, 1.0, &MassOptions::default()).unwrap().volume.value(), s[0] * s[1] * s[2]);
    for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
        match boolean(OpKey(100), op, &c, &[Tool { key: ToolKey(1), body: &b, place: Rigid::IDENTITY }]) {
            Err(e) => println!("R {op:?} refused {}", format!("{e:?}").chars().take(60).collect::<String>()),
            Ok((x, _)) => {
                let v: Vec<String> = [None, Some(1e-3), Some(1e-4), Some(1e-5), Some(1e-6)].map(|chord| mass(&x, 1.0, &MassOptions { chord, ..MassOptions::default() }).map_or("NO".into(), |m| format!("{:.9e}", m.volume.value()))).into();
                let f: Vec<usize> = [1e-4, 1e-5, 1e-6].iter().map(|&c| ryukei::mesh::tessellate(&x, &ryukei::mesh::MeshParams::new(c, 0.5)).map_or(99, |m| m.faults.len())).collect();
                println!("R {op:?} faces {} check {} self {} mass {v:?} mesh faults {f:?}", x.faces().count(), ryukei::check::check(&x).len(), ryukei::check::check_intersections(&x).len());
            }
        }
    }
}
