//! Pins standing in a plate against a hole's wall, united with it (issue
//! #2505): where a pin's side touches the wall inside the plate, nothing
//! of it is left there, and the joined solid meets itself only where the
//! two rims touch on the plate's face, which is sound. Every one built is
//! judged by its exact volume, the checker and the self-intersection
//! check; what would touch itself along a line is refused with the place.

use rayon::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Frame, Point3, Rigid, UnitVector3, Vector3};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei::{BooleanError, Error};
use std::f64::consts::PI;

const MM: f64 = 1e-3;

/// The plate's thickness, its faces at 0 and `H`.
const H: f64 = 4.0 * MM;

/// The hole whose wall the pins stand against.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wall {
    /// Straight through, 3 mm in radius.
    Cylinder,
    /// A cone through, 3 mm in radius at the top and 2 mm at the bottom.
    Cone,
    /// Half a torus sunk in the top, 2 to 4 mm from its axis: pins
    /// outside it.
    TorusOut,
    /// The same, pins in the island within.
    TorusIn,
}

/// A pin: its radius, the angle round the hole it stands at, its gap from
/// the wall (negative across it), how far it goes down from the top of
/// the plate and how far up, whether it leans along a cone's wall.
#[derive(Clone, Copy, Debug)]
struct Pin {
    r: f64,
    turn: f64,
    gap: f64,
    down: f64,
    up: f64,
    leans: bool,
    /// How far the pin is turned about its own axis: where its seam is.
    spin: f64,
}

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

fn unite(target: &Body, tools: &[Body], op: BooleanOp) -> Result<Body, Error> {
    let tools: Vec<Tool> = tools
        .iter()
        .enumerate()
        .map(|(i, body)| Tool {
            key: ToolKey(i as u128 + 1),
            body,
            place: Rigid::IDENTITY,
        })
        .collect();
    boolean(OpKey(100), op, target, &tools).map(|(b, _)| b)
}

/// The plate with its hole, and its volume.
fn plate(wall: Wall) -> (Body, f64) {
    let side = 24.0 * MM;
    let block = primitive::block(OpKey(1), side, side, H, &at(-side / 2.0, -side / 2.0, 0.0));
    let (tool, hole) = match wall {
        Wall::Cylinder => {
            let r = 3.0 * MM;
            let rod = primitive::cylinder(OpKey(2), r, 3.0 * H, &at(0.0, 0.0, -H));
            (rod, PI * r * r * H)
        }
        Wall::Cone => {
            // A quarter of a millimetre in radius for each of height.
            let (low, high) = (1.0 * MM, 4.0 * MM);
            let cone = primitive::frustum(OpKey(2), low, high, 3.0 * H, &at(0.0, 0.0, -H));
            let (a, b) = (2.0 * MM, 3.0 * MM);
            (cone, PI * H / 3.0 * (a * a + a * b + b * b))
        }
        Wall::TorusOut | Wall::TorusIn => {
            let (major, minor) = (3.0 * MM, 1.0 * MM);
            let ring = primitive::torus(OpKey(2), major, minor, &at(0.0, 0.0, H));
            (ring, PI * PI * major * minor * minor)
        }
    };
    let holed = unite(&block.unwrap().0, &[tool.unwrap().0], BooleanOp::Subtract);
    (holed.unwrap(), side * side * H - hole)
}

/// The pin's body, and how much of it is outside the plate.
fn pin(wall: Wall, p: &Pin, key: u128) -> (Body, f64) {
    let spin = Rigid::rotation(
        UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        p.spin,
    );
    let out = |x: f64| {
        Vector3::new(
            x * ryukei::math::cos(p.turn),
            x * ryukei::math::sin(p.turn),
            0.0,
        )
    };
    let area = PI * p.r * p.r;
    if p.leans {
        // Along the cone's ruling, whose point on the top is `3 mm` out.
        let up = Vector3::new(0.0, 0.0, 1.0);
        let along = (out(0.25) + up).normalize().unwrap().get();
        let normal = (out(1.0) - up * 0.25).normalize().unwrap().get();
        let top = Point3::new(0.0, 0.0, H) + out(3.0 * MM) + normal * (p.r + p.gap);
        // Where the axis meets the top, from there.
        let s = (H - top.z) / along.z;
        let foot = top + along * (s - p.down);
        let frame = Frame::new(foot, along, normal).unwrap();
        let body = primitive::cylinder(
            OpKey(key),
            p.r,
            p.down + p.up,
            &Rigid::from_frame(&frame).then_after(&spin),
        );
        return (body.unwrap().0, area * p.up);
    }
    let from = match wall {
        Wall::Cylinder | Wall::Cone => 3.0 * MM + p.r + p.gap,
        Wall::TorusOut => 4.0 * MM + p.r + p.gap,
        Wall::TorusIn => 2.0 * MM - p.r - p.gap,
    };
    let foot = out(from);
    let place = at(foot.x, foot.y, H - p.down).then_after(&spin);
    let body = primitive::cylinder(OpKey(key), p.r, p.down + p.up, &place);
    let below = (p.down - H).max(0.0);
    (body.unwrap().0, area * (p.up + below))
}

/// What became of a union: built and sound, or refused and why.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Outcome {
    Built,
    /// Would touch itself, at a place.
    Touches(Point3),
    Uncertain,
}

/// Unites the pins with their plate and judges what comes back.
fn judged(wall: Wall, pins: &[Pin]) -> Outcome {
    let (target, mut want) = plate(wall);
    let mut tools = Vec::new();
    let mut slack = 0.0;
    for (i, p) in pins.iter().enumerate() {
        let (body, outside) = pin(wall, p, 10 + i as u128);
        want += outside;
        // What a pin across the wall, or a gap closed, adds or takes: a
        // lens no wider than the gap.
        let gap = p.gap.abs() + 2e-8;
        slack += gap * 2.0 * ryukei::math::sqrt(4.0 * gap * p.r) * p.down.min(H);
        tools.push(body);
    }
    let case = || format!("{wall:?} {pins:?}");
    let built = match unite(&target, &tools, BooleanOp::Unite) {
        Ok(b) => b,
        Err(Error::InvalidBoolean(BooleanError::NonManifold { at, .. })) => {
            return Outcome::Touches(at);
        }
        Err(Error::InvalidBoolean(BooleanError::Uncertain { .. })) => return Outcome::Uncertain,
        Err(e) => panic!("{}: {e:?}", case()),
    };
    assert_eq!(check(&built), [], "{}", case());
    assert_eq!(check_intersections(&built), [], "{}", case());
    let options = ryukei::measure::MassOptions {
        // A coarse mesh widens only the bound, not the value.
        chord: Some(1e-3),
        ..Default::default()
    };
    let got = ryukei::measure::mass(&built, 1.0, &options)
        .unwrap()
        .volume
        .value();
    // Between two rims that touch, quadrature is good to some 1e-8.
    assert!(
        (got - want).abs() <= slack + 1.5e-8 * want,
        "{}: {got:e} against {want:e}",
        case()
    );
    Outcome::Built
}

const PIN: Pin = Pin {
    r: MM,
    turn: 0.0,
    gap: 0.0,
    down: 2.0 * MM,
    up: 2.0 * MM,
    leans: false,
    spin: 0.0,
};

/// The issue's pin, and the same solid made the other way, by a pin that
/// starts on the plate's face.
#[test]
fn a_pin_sunk_against_a_holes_wall_is_joined() {
    for spin in [0.0, PI] {
        for down in [0.0, 1.0 * MM, 2.0 * MM, H, 5.0 * MM] {
            let pin = Pin { down, spin, ..PIN };
            assert_eq!(judged(Wall::Cylinder, &[pin]), Outcome::Built, "{pin:?}");
        }
    }
}

/// A pin in the hole itself, its side touching the wall: joined they
/// would meet along a line alone. Refused, with a place on that line.
#[test]
fn a_pin_within_a_hole_touching_its_wall_is_refused_at_the_line() {
    let (target, _) = plate(Wall::Cylinder);
    for spin in [0.0, PI] {
        for down in [1.0 * MM, 2.0 * MM, H, 5.0 * MM] {
            let turned = Rigid::rotation(
                UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
                spin,
            );
            let place = at(2.0 * MM, 0.0, H - down).then_after(&turned);
            let pin = primitive::cylinder(OpKey(3), MM, down + 2.0 * MM, &place)
                .unwrap()
                .0;
            match unite(&target, &[pin], BooleanOp::Unite) {
                Err(Error::InvalidBoolean(BooleanError::NonManifold { at, faces })) => {
                    assert!(
                        (at.x - 3.0 * MM).abs() < 1e-8 && at.y.abs() < 1e-8,
                        "{at:?}"
                    );
                    assert!(
                        at.z > (H - down).max(0.0) - 1e-8 && at.z < H + 1e-8,
                        "{at:?}"
                    );
                    assert!(faces.len() > 1, "{faces:?}");
                }
                other => panic!("{spin} {down}: {:?}", other.map(|b| b.counts())),
            }
        }
    }
}

/// Seeded pins, one to three to a hole, touching its wall to the bit or
/// within a few nanometres either side, or a micrometre off. Each is
/// joined soundly, or refused with a place or the faces that couldn't be
/// told apart, never as a result that failed its check.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build: CI runs it in release"
)]
fn seeded_pins_join_or_say_where() {
    let mut x = 0x2505u64;
    let mut next = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % n as u64) as usize
    };
    const GAPS: [f64; 9] = [0.0, 0.0, 0.0, -1e-9, 1e-9, -5e-9, 5e-9, -1e-6, 1e-6];
    let (mut built, mut touches, mut uncertain) = (0, 0, 0);
    let mut cases = Vec::new();
    for _ in 0..480 {
        let wall = [
            Wall::Cylinder,
            Wall::Cylinder,
            Wall::Cone,
            Wall::TorusOut,
            Wall::TorusIn,
        ][next(5)];
        // A quarter turn apart, so that they don't meet.
        let first = [0, 0, 1, 2, 3][next(5)];
        let pins: Vec<Pin> = (0..1 + next(3))
            .map(|k| {
                let leans = wall == Wall::Cone && next(3) == 0;
                let most = if leans { 20 } else { 50 };
                // The hole's seam is at 0.
                let off = [0.0, 0.0, 0.3, -0.2][next(4)];
                let r = [0.4, 0.7, 0.9][next(3)] * MM;
                let r = if wall == Wall::TorusIn { 0.5 * r } else { r };
                // One leaning to touch the cone all along a line is refused,
                // after minutes (#2934): those come near it only.
                let gap = match GAPS[next(GAPS.len())] {
                    0.0 if leans => 5e-9,
                    gap => gap,
                };
                let turn = ((first + k) % 4) as f64 * PI / 2.0 + off;
                Pin {
                    r,
                    turn,
                    gap,
                    down: (5 + next(most)) as f64 * 0.1 * MM,
                    up: (5 + next(20)) as f64 * 0.1 * MM,
                    leans,
                    spin: [0.0, turn, turn + PI, 1.0][next(4)],
                }
            })
            .collect();
        cases.push((wall, pins));
    }
    let outcomes: Vec<Outcome> = cases.par_iter().map(|(w, p)| judged(*w, p)).collect();
    for outcome in outcomes {
        match outcome {
            Outcome::Built => built += 1,
            Outcome::Touches(_) => touches += 1,
            Outcome::Uncertain => uncertain += 1,
        }
    }
    println!("{built} built, {touches} touch, {uncertain} uncertain");
    assert!(built > 400, "{built} built");
}
