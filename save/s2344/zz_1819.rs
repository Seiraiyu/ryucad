use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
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
    let place = Rigid::from_frame(
        &Frame::new(
            Point3::new(-0.00011372661898295493, -0.0002546842871015277, -0.005664288949917871),
            Vector3::new(0.020054195919674684, 0.044908737283021055, 0.9987897849606092),
            Vector3::new(0.4072532061377801, 0.9119900551169179, -0.049182979356075025),
        )
        .unwrap(),
    );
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
                    println!("S   chord {chord:e} {:?}", mass(&b, 1.0, &MassOptions { chord: Some(chord), ..MassOptions::default() }).map(|m| m.volume.value()));
                }
            }
        }
    }
}
