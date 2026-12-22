use ryukei::blend::{BlendKind, EdgeBlend, blend};
use ryukei::check::check;
use ryukei::geom::Vector3;
use ryukei::name::OpKey;
use ryukei::topo::Body;
use ryustep::{LengthUnit, Product, ReadOptions, WriteModel, WriteOptions, read, write};
use std::f64::consts::PI;
const MM: f64 = 1e-3;

fn elliptic_prism(a: f64, b: f64, h: f64) -> Body {
    use ryukei::geom::{Curve2, Ellipse2, Frame, Frame2, Point2, Point3, Vector2};
    use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
    let f = Frame2::new(Point2::new(0.0, 0.0), Vector2::new(1.0, 0.0), true).unwrap();
    let e = Curve2::Ellipse2(Ellipse2::new(f, a * MM, b * MM).unwrap());
    let z = Vector3::new(0.0, 0.0, 1.0);
    let frame = Frame::new(Point3::ORIGIN, z, Vector3::new(1.0, 0.0, 0.0)).unwrap();
    let profile = ValidProfile::new(Profile { frame, loops: vec![Loop { key: LoopKey(1), segments: vec![Segment { key: SegmentKey(10), curve: e, t0: 0.0, t1: 2.0 * PI }] }] }).unwrap();
    extrude(OpKey(2), &profile, z, 0.0, h * MM).unwrap().0
}

fn volume(b: &Body) -> f64 {
    let m = ryukei::mesh::tessellate(b, &ryukei::mesh::MeshParams::new(1e-7, 0.2)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    ryukei_testkit::mesh::volume_and_area(&m).0
}

#[test]
fn zz_banded_step() {
    let b = elliptic_prism(20.0, 10.0, 10.0);
    let top = b.edges().filter(|&e| { let x = b.edge(e).unwrap(); let p = b.vertex(x.start).unwrap().point; p.z > 5.0 * MM }).map(|e| b.edge(e).unwrap().name).next().unwrap();
    for r in [1.0, 2.0, 2.4, 2.6] {
        let (f, _) = blend(OpKey(9), &b, &[EdgeBlend { edge: top, kind: BlendKind::Fillet { radius: r * MM } }]).unwrap();
        let o = WriteOptions { unit: LengthUnit::Millimeter, file_name: "t".into(), time_stamp: "2026-12-22T00:00:00".into(), ..WriteOptions::default() };
        let bytes = write(&WriteModel { products: vec![Product { id: "p".into(), name: "p".into(), bodies: vec![f.clone()], children: vec![], ..Default::default() }] }, &o);
        match bytes {
            Err(e) => { eprintln!("S r={r}: write ERR {e:?}"); continue; }
            Ok(bytes) => {
                let m = read(&bytes, &ReadOptions { key: OpKey(5), heal: Default::default() }).unwrap();
                match m.bodies[0].result.clone() {
                    Ok((g, _, _)) => eprintln!("S r={r}: back check={} vol {:.4} vs {:.4} mm3", check(&g).len(), volume(&g) / 1e-9, volume(&f) / 1e-9),
                    Err(e) => eprintln!("S r={r}: read ERR {e:?}"),
                }
            }
        }
    }
}
