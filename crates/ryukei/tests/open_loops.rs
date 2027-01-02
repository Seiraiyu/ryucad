//! Curves round from a vertex back to it that don't close: a vertex where
//! edges touch takes in points a few micrometres apart, and a way round
//! between two of them is no closed edge (issues #2939, #2941).

use rayon::prelude::*;
use ryukei::BooleanError;
use ryukei::Error;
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

/// A place at `(x, y, z)`, turned about the vertical there.
fn at(x: f64, y: f64, z: f64, spin: f64) -> Rigid {
    let up = UnitVector3::exact(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    Rigid::translation(Vector3::new(x, y, z)).then_after(&Rigid::rotation(up, spin))
}

/// The plate, its top at 0.
fn block() -> Body {
    let corner = at(-SIDE / 2.0, -SIDE / 2.0, -H, 0.0);
    primitive::block(OpKey(1), SIDE, SIDE, H, &corner)
        .unwrap()
        .0
}

fn join(op: BooleanOp, target: &Body, tool: &Body) -> Result<Body, Error> {
    let tool = Tool {
        key: ToolKey(1),
        body: tool,
        place: Rigid::IDENTITY,
    };
    boolean(OpKey(100), op, target, &[tool]).map(|(b, _)| b)
}

/// The body is sound and has the volume wanted, within `slack` of it.
fn judge(b: &Body, want: f64, slack: f64, case: &str) {
    assert_eq!(check(b), [], "{case}");
    assert_eq!(check_intersections(b), [], "{case}");
    // A coarse mesh widens only the bound, not the value.
    let options = ryukei::measure::MassOptions {
        chord: Some(1e-3),
        ..Default::default()
    };
    let got = ryukei::measure::mass(b, 1.0, &options).unwrap();
    let got = got.volume.value();
    assert!(
        (got - want).abs() <= slack * want,
        "{case}: {got:e} {want:e}"
    );
}

/// A pin through a plate's cone hole, its side a few nanometres across or
/// short of the wider rim: the curve its side and the cone meet in goes
/// out over the rim and comes back a few micrometres on, or passes the
/// touch. It was one edge from the touch back to it, or the rims were
/// left crossing. Refused is right too where the faces are too near to
/// tell.
#[test]
fn a_pin_a_hair_off_a_cones_rim_is_joined_right_or_refused() {
    let (low, high) = (2.0 * MM, 3.0 * MM);
    // One millimetre in radius for the plate's thickness.
    let cone = primitive::frustum(
        OpKey(2),
        low - MM,
        high + MM,
        3.0 * H,
        &at(0.0, 0.0, -2.0 * H, 0.0),
    );
    let holed = join(BooleanOp::Subtract, &block(), &cone.unwrap().0).unwrap();
    let hole = PI * H / 3.0 * (low * low + low * high + high * high);
    let mut cases = Vec::new();
    for (r, turn) in [(0.5, 1.1), (0.3, 2.6), (0.5, 0.0)] {
        for gap in [-6.25, -5.5, -5.25, -5.0, -4.75, 5.0, 5.25, 6.0] {
            cases.push((r * MM, turn, gap * 1e-9));
        }
    }
    let built: usize = cases
        .par_iter()
        .map(|&(r, turn, gap)| {
            let case = format!("{r:e} {turn} {gap:e}");
            let out = high - r - gap;
            let (x, y) = (out * ryukei::math::cos(turn), out * ryukei::math::sin(turn));
            let pin = primitive::cylinder(OpKey(3), r, H + 2.0 * MM, &at(x, y, -H, 0.0)).unwrap();
            match join(BooleanOp::Unite, &holed, &pin.0) {
                Ok(b) => {
                    // Inside the cone the pin's foot runs into the wall.
                    let want = SIDE * SIDE * H - hole + PI * r * r * 2.0 * MM + inside(r, out);
                    judge(&b, want, 1e-7, &case);
                    1
                }
                Err(Error::InvalidBoolean(
                    BooleanError::Uncertain { .. } | BooleanError::NonManifold { .. },
                )) => 0,
                Err(e) => panic!("{case}: {e:?}"),
            }
        })
        .sum();
    assert!(built >= 12, "{built} of {} built", cases.len());
}

/// How much of a pin of radius `r` at `out` from the axis stands within
/// the cone hole: each height's two discs in common, by midpoints.
fn inside(r: f64, out: f64) -> f64 {
    let n = 20_000;
    let sum: f64 = (0..n)
        .map(|k| {
            let z = (f64::from(k) + 0.5) / f64::from(n);
            shared(r, (2.0 + z) * MM, out)
        })
        .sum();
    sum * H / f64::from(n)
}

/// The area two discs have in common, their centres `d` apart.
fn shared(a: f64, b: f64, d: f64) -> f64 {
    if d <= b - a {
        return PI * a * a;
    }
    let half = |p: f64, q: f64| {
        let x = (d * d + p * p - q * q) / (2.0 * d);
        let w = ryukei::math::acos((x / p).clamp(-1.0, 1.0));
        p * p * (w - 0.5 * ryukei::math::sin(2.0 * w))
    };
    half(a, b) + half(b, a)
}

/// Blind bores one after another, their rims all through one point: the
/// issue's, then others. Two of the third's crossings are one vertex with
/// the point the first two touch at, and what was left of its circle was
/// joined into one edge from that vertex back to it, short of its turn.
#[test]
fn bores_with_their_rims_through_one_point_are_cut_right() {
    let quarter = PI / 2.0;
    // Radius, the way to the centre, depth, and where the seam is.
    let chains: [&[(f64, f64, f64, f64)]; 3] = [
        &[
            (1.5, PI, 1.0, 0.0),
            (1.0, quarter, 2.0, -quarter),
            (3.0, quarter, 1.0, -quarter),
        ],
        &[
            (1.0, 0.0, 2.0, PI),
            (2.0, quarter, 1.0, -quarter),
            (1.5, quarter, 3.0, -quarter),
        ],
        &[
            (2.0, PI, 1.0, 0.0),
            (1.0, PI, 3.0, 0.0),
            (1.5, -quarter, 2.0, quarter),
        ],
    ];
    for bores in chains {
        let mut b = block();
        let mut cut: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (i, &(r, way, deep, seam)) in bores.iter().enumerate() {
            let (x, y) = (
                r * ryukei::math::cos(way) * MM,
                r * ryukei::math::sin(way) * MM,
            );
            let place = at(x, y, -deep * MM, seam);
            let tool = primitive::cylinder(OpKey(10 + i as u128), r * MM, deep * MM, &place);
            b = join(BooleanOp::Subtract, &b, &tool.unwrap().0).unwrap();
            cut.push((x, y, r * MM, deep * MM));
            let want = SIDE * SIDE * H - bored(&cut);
            judge(&b, want, 1e-7, &format!("{bores:?} after {}", i + 1));
        }
    }
}

/// The volume bores take together, by strips of each millimetre's discs.
fn bored(cut: &[(f64, f64, f64, f64)]) -> f64 {
    let n = 100_000;
    let wide = 12.0 * MM / f64::from(n);
    let layer = |z: f64| {
        let discs: Vec<_> = cut.iter().filter(|c| c.3 > z).collect();
        let strip = |k: i32| {
            let x = -6.0 * MM + (f64::from(k) + 0.5) * wide;
            let mut spans: Vec<(f64, f64)> = discs
                .iter()
                .filter(|c| (x - c.0).abs() < c.2)
                .map(|c| {
                    let h = (c.2 * c.2 - (x - c.0) * (x - c.0)).sqrt();
                    (c.1 - h, c.1 + h)
                })
                .collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut end = f64::NEG_INFINITY;
            let mut long = 0.0;
            for (a, b) in spans {
                long += (b - a.max(end)).max(0.0);
                end = end.max(b);
            }
            long
        };
        (0..n).map(strip).sum::<f64>() * wide
    };
    (0..4).map(|k| layer((f64::from(k) + 0.5) * MM) * MM).sum()
}
