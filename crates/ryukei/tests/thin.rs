//! Thin regions (ryucad 36, design 1230, #1293): faces of one body that
//! don't touch yet lie closer than a threshold, found and told apart.

use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Rigid, Vector3};
use ryukei::measure::{ThinKind, ThinOptions, Value, thin};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;

const MM: f64 = 1e-3;
const UM: f64 = 1e-6;

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

fn run(op: BooleanOp, target: &Body, tools: &[(&Body, Rigid)]) -> Body {
    let tools: Vec<Tool> = tools
        .iter()
        .enumerate()
        .map(|(i, (b, place))| Tool {
            key: ToolKey(i as u128 + 1),
            body: b,
            place: *place,
        })
        .collect();
    boolean(OpKey(100), op, target, &tools).unwrap().0
}

/// The plate #1293 found: 20 × 20 × 6 mm, a ⌀6 mm bore cut up from
/// below and stopping `skin` short of the top.
fn skinned(skin: f64) -> Body {
    let plate = primitive::block(OpKey(1), 20.0 * MM, 20.0 * MM, 6.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let bore = primitive::cylinder(OpKey(2), 3.0 * MM, 7.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let top = 6.0 * MM - skin;
    run(
        BooleanOp::Subtract,
        &plate,
        &[(&bore, at(10.0 * MM, 10.0 * MM, top - 7.0 * MM))],
    )
}

fn ten_um() -> ThinOptions {
    ThinOptions {
        threshold: 10.0 * UM,
    }
}

#[test]
fn a_skin_three_microns_thick_is_a_wall_found_exactly() {
    let r = thin(&skinned(3.0 * UM), &ten_um()).unwrap();
    assert!(r.unchecked.is_empty(), "{r:?}");
    assert_eq!(r.thin.len(), 1, "{r:?}");
    let t = r.thin[0];
    assert_eq!(t.kind, ThinKind::Wall);
    assert!(t.distance.holds(3.0 * UM, 1e-12), "{:?}", t.distance);
    assert!(matches!(t.distance, Value::Exact(_)), "{:?}", t.distance);
}

#[test]
fn a_clean_through_bore_and_a_millimetre_skin_are_not_thin() {
    // The bore through the top (no skin), and one stopping 1 mm short.
    for skin in [-0.5 * MM, 1.0 * MM] {
        let r = thin(&skinned(skin), &ten_um()).unwrap();
        assert!(r.thin.is_empty() && r.unchecked.is_empty(), "{skin}: {r:?}");
    }
    // A threshold of zero finds nothing, even the skin.
    let none = thin(&skinned(3.0 * UM), &ThinOptions { threshold: 0.0 }).unwrap();
    assert!(none.thin.is_empty());
}
