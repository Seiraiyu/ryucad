use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Rigid, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
fn vol(b: &Body) -> String {
    if b.faces().next().is_none() { return "empty".into(); }
    match mass(b, 1.0, &MassOptions { chord: Some(1e-4), ..MassOptions::default() }) {
        Ok(m) => format!("{:.12e}", m.volume.value()), Err(e) => format!("mass {e:?}") }
}
fn case(tag: &str, r: f64, h: f64, s: [f64; 3], o: [f64; 3]) {
    let a = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap().0;
    let b = primitive::block(OpKey(2), s[0], s[1], s[2], &Rigid::translation(Vector3::new(o[0], o[1], o[2]))).unwrap().0;
    let va = vol(&a);
    for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
        let r = boolean(OpKey(100), op, &a, &[Tool { key: ToolKey(1), body: &b, place: Rigid::IDENTITY }]);
        match r {
            Ok((x, _)) => {
                let ci = check_intersections(&x);
                println!("NEAR {tag} {op:?}: faces {} vol {} (cone {va}) check {:?} self {}", x.faces().count(), vol(&x), check(&x), ci.len());
                if !ci.is_empty() { println!("NEAR   fault {ci:?}"); 
                    if std::env::var("DUMP").is_ok() { println!("{x:#?}"); } }
            }
            Err(e) => println!("NEAR {tag} {op:?}: {e:?}"),
        }
    }
}
#[test]
fn zz_near() {
    let nm = 1e-9;
    let pick = std::env::var("ONLY").unwrap_or_default();
    let on = |n: &str| pick.is_empty() || pick == n;
    if on("1") { for e in [0., 10., 20., 25., 30., 35., 40., 50., 60., 80., 100., 200., 1000.] {
        case(&format!("1 e={e}"), 0.1, 0.1, [0.0464, 0.0607, 0.045], [-0.0364, -0.0607, 0.045 + e * nm]);
    } }
    if on("2") { for e in [-60., -40., -30., -20., -15., -10., 0., 10., 20.] {
        case(&format!("2 e={e}"), 0.05, 0.1, [0.0028, 0.0008, 0.004], [0.04, -0.00016, 0.016 + e * nm]);
    } }
    if on("3a") { for e in [-60., -40., -20., 0., 20., 40., 60.] {
        case(&format!("3a e={e}"), 0.02, 0.01, [0.0005, 0.0002, 0.0014], [0.0055, -0.0001, 0.0056 + e * nm]);
    } }
    if on("3b") { for e in [-60., -40., -20., 0., 20., 40., 60.] {
        case(&format!("3b e={e}"), 0.01, 0.01, [0.0014, 0.0003, 0.001], [0.0066, -0.00015, 0.001 + e * nm]);
    } }
}
