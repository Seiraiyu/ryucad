use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Rigid, UnitVector3, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive;

#[test]
fn seed_1819() {
    let (r, h) = (0.0017456056981758044, 0.035449115989588206);
    let down = Rigid::translation(Vector3::new(0.0, 0.0, -h));
    let cone = primitive::cone(OpKey(1), r, h, &down).unwrap().0;
    let size = [0.16548061484042262, 0.16241372550084993, 0.016324610614536005];
    let block = primitive::block(OpKey(2), size[0], size[1], size[2], &Rigid::IDENTITY).unwrap().0;
    let place = Rigid::translation(Vector3::new(3.779603151266055e-9, 0.0, 0.0))
        .then_after(&Rigid::rotation(UnitVector3::Z, 1.150811424695765))
        .then_after(&Rigid::rotation(UnitVector3::Y, 0.049202829626078436))
        .then_after(&Rigid::translation(Vector3::new(0.0, 0.0, -0.0056711522636780495)));
    println!("S place {place:?}");
    let tool = [Tool { key: ToolKey(1), body: &block, place }];
    for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
        match boolean(OpKey(9), op, &cone, &tool) {
            Err(e) => println!("S {op:?} {e:?}"),
            Ok((b, _)) => {
                let hash = format!("{b:?}").bytes().fold(0xcbf29ce484222325u64, |h, x| (h ^ x as u64).wrapping_mul(0x100000001b3));
                println!("S {op:?} faces {} hash {hash:x} check {} self {}", b.faces().count(), ryukei::check::check(&b).len(), ryukei::check::check_intersections(&b).len());
                println!("S   default {:?}", mass(&b, 1.0, &MassOptions::default()).map(|m| m.volume.value()));
                for chord in [1e-3, 1e-4, 1e-5, 1e-6] {
                    let m = ryukei::mesh::tessellate(&b, &ryukei::mesh::MeshParams::new(chord, 0.5));
                    println!("S   mesh {chord:e} {:?}", m.map(|m| format!("{:?}", m.faults)));
                }
                for chord in [1e-3, 1e-4, 1e-5, 1e-6] {
                    println!("S   chord {chord:e} {:?}", mass(&b, 1.0, &MassOptions { chord: Some(chord), ..MassOptions::default() }).map(|m| m.volume.value()));
                }
            }
        }
    }
}
