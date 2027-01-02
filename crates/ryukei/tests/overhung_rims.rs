//! Pins standing on a plate with a foot that hangs a few nanometres over
//! a hole's rim (issue #2935). Past the resolution and within four of it,
//! the overhang is taken for none, the two rims for one edge between
//! their crossings, and that edge must be as tolerant as they are far
//! apart, whatever edge it is joined to after.

use rayon::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Rigid, UnitVector3, Vector3};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use std::f64::consts::PI;

const MM: f64 = 1e-3;
const SIDE: f64 = 24.0 * MM;
const H: f64 = 4.0 * MM;

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

fn join(op: BooleanOp, target: &Body, tool: &Body) -> Body {
    let tool = Tool {
        key: ToolKey(1),
        body: tool,
        place: Rigid::IDENTITY,
    };
    boolean(OpKey(100), op, target, &[tool]).unwrap().0
}

/// The plate with a hole 3 mm in radius at its top: straight, a cone
/// narrowing to 2 mm at the bottom, or half a torus sunk in the top (4 mm
/// to its outer rim). With its volume and the rim's radius.
fn plates() -> Vec<(&'static str, Body, f64, f64)> {
    let block = primitive::block(OpKey(1), SIDE, SIDE, H, &at(-SIDE / 2.0, -SIDE / 2.0, 0.0));
    let block = block.unwrap().0;
    let (r, below) = (3.0 * MM, at(0.0, 0.0, -H));
    let rod = primitive::cylinder(OpKey(2), r, 3.0 * H, &below);
    let cone = primitive::frustum(OpKey(2), 1.0 * MM, 4.0 * MM, 3.0 * H, &below);
    let ring = primitive::torus(OpKey(2), r, MM, &at(0.0, 0.0, H));
    let (a, b) = (2.0 * MM, 3.0 * MM);
    [
        ("cylinder", rod, PI * r * r * H, r),
        ("cone", cone, PI * H / 3.0 * (a * a + a * b + b * b), r),
        ("torus", ring, PI * PI * r * MM * MM, 4.0 * MM),
    ]
    .into_iter()
    .map(|(name, tool, hole, rim)| {
        let holed = join(BooleanOp::Subtract, &block, &tool.unwrap().0);
        (name, holed, SIDE * SIDE * H - hole, rim)
    })
    .collect()
}

/// Every body is sound, and its volume is the plate's and the pin's, at
/// overhangs from about the resolution to ten times it, with the hole's
/// seam under the pin and away from it. Some gave a body whose
/// edge, or vertex, lay farther off a face than its tolerance.
#[test]
fn a_pins_foot_a_hair_over_a_holes_rim_makes_a_sound_body() {
    let plates = plates();
    let mut cases = Vec::new();
    for plate in &plates {
        for turn in [0.0, 1.1] {
            for over in [1.5e-8, 2.5e-8, 4e-8, 1e-7] {
                cases.push((plate, MM, turn, over));
            }
        }
    }
    cases.par_iter().for_each(|&(plate, r, turn, over)| {
        let (name, holed, volume, rim) = plate;
        let case = format!("{name} {r:e} {turn} {over:e}");
        let out = rim + r - over;
        let (x, y) = (out * ryukei::math::cos(turn), out * ryukei::math::sin(turn));
        let pin = primitive::cylinder(OpKey(3), r, 2.0 * MM, &at(x, y, H)).unwrap();
        let built = join(BooleanOp::Unite, holed, &pin.0);
        assert_eq!(check(&built), [], "{case}");
        assert_eq!(check_intersections(&built), [], "{case}");
        // A coarse mesh widens only the bound, not the value.
        let options = ryukei::measure::MassOptions {
            chord: Some(1e-3),
            ..Default::default()
        };
        let mass = ryukei::measure::mass(&built, 1.0, &options).unwrap();
        let (got, want) = (mass.volume.value(), volume + PI * r * r * 2.0 * MM);
        assert!(
            (got - want).abs() <= 2e-8 * want,
            "{case}: {got:e} {want:e}"
        );
    });
}

/// A second pin over the place on a cone's rim where a first one hangs
/// (issue #2946): the rim's pieces there are tolerant, on circles of their
/// own, and the one they are joined into must cover the widest.
#[test]
fn a_second_pin_over_the_same_place_on_a_rim_makes_a_sound_body() {
    let (_, holed, _, rim) = plates().swap_remove(1);
    for spin in [[0.0, 0.0], [1.0, PI]] {
        let mut built = holed.clone();
        for (k, (r, over)) in [(0.5 * MM, 2.5e-8), (MM, 4e-8)].into_iter().enumerate() {
            let turn = Rigid::rotation(UnitVector3::Z, spin[k]);
            let place = at(rim + r - over, 0.0, H).then_after(&turn);
            let pin = primitive::cylinder(OpKey(3 + k as u128), r, 2.0 * MM, &place);
            built = join(BooleanOp::Unite, &built, &pin.unwrap().0);
            assert_eq!(check(&built), [], "{spin:?} pin {k}");
            assert_eq!(check_intersections(&built), [], "{spin:?} pin {k}");
        }
    }
}
