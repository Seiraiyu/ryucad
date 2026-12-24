//! Seeded offsets through a fold (ryukei 31.D, #1720): star prisms, a
//! periodic cubic B-spline through 8 to 12 radii extruded 2, each shrunk
//! at fractions of the way from its first fold (its least radius of
//! convex curvature) to where it vanishes (its section's inradius). Each
//! case builds and checks clean or refuses with a typed error; built
//! volumes fall as the distance grows, and lie within the grid's bound of
//! the section's erosion times the height less twice the distance.
//!
//! A census, not a share: plan 1669's bar of three quarters built was cut
//! to the measured floor by the coxswain (2026-12-23). Stars have several
//! folds and concave stretches whose parts cross in ways the elliptic
//! prism doesn't, and most refuse `Uncertain` (the follow-up issue). The
//! seeds are pinned, so the floor measures regressions: at least 10 of
//! the 120 cases built, and none `Topology(Inconsistent)`.
//!
//! The spline ellipsoids of plan 1669's Task 7 are left to the follow-up
//! with its end-to-end case (their regular part's offset crosses
//! itself). Release only: its own step in full.yml.

use ryukei::Error;
use ryukei::check::{check, check_intersections};
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::OpKey;
use ryukei::offset::{OffsetSpec, offset_body};
use ryukei::topo::Body;
use ryukei_testkit::folds::fold_prism;
use std::collections::BTreeMap;

const SEEDS: u64 = 24;
const FRACTIONS: [f64; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];
const H: f64 = 2.0;

fn volume(b: &Body) -> f64 {
    let m = tessellate(b, &MeshParams::new(5e-4, 0.1)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(b, &m).unwrap();
    m.welded_triangles()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn star_prisms_shrunk_through_their_folds() {
    let (mut built, mut refused) = (0usize, 0usize);
    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    for seed in 0..SEEDS {
        let p = fold_prism(OpKey(0xf0), seed, H).expect("a star prism");
        if p.min_radius >= p.inradius {
            println!("seed {seed}: no fold before it vanishes");
            continue;
        }
        let mut last = f64::INFINITY;
        for f in FRACTIONS {
            let d = p.min_radius + f * (p.inradius - p.min_radius);
            let spec = OffsetSpec {
                distance: -d,
                faces: Vec::new(),
            };
            match offset_body(OpKey(0xf1), &p.body, &spec) {
                Ok((o, _)) => {
                    assert_eq!(check(&o), [], "seed {seed}, by -{d}");
                    assert_eq!(check_intersections(&o), [], "seed {seed}, by -{d}");
                    let got = volume(&o);
                    let (area, bound) = p.eroded_area(d);
                    let slab = H - 2.0 * d;
                    assert!(
                        (got - area * slab).abs() <= bound * slab + 2e-3 * area * slab,
                        "seed {seed}, by -{d}: {got} against {} ± {}",
                        area * slab,
                        bound * slab
                    );
                    assert!(got <= last, "seed {seed}, by -{d}: {got} after {last}");
                    last = got;
                    built += 1;
                }
                Err(e) => {
                    println!("seed {seed}, by -{d}: {e:?}");
                    let kind = match &e {
                        Error::InvalidOffset(o) => format!("{o:?}")
                            .split([' ', '(', '{'])
                            .next()
                            .unwrap_or("")
                            .to_string(),
                        other => format!("{other:?}"),
                    };
                    *outcomes.entry(kind).or_default() += 1;
                    assert!(
                        !matches!(e, Error::Topology(_)),
                        "seed {seed}, by -{d}: {e:?}"
                    );
                    refused += 1;
                }
            }
        }
    }
    println!("built {built}, refused {refused}: {outcomes:?}");
    assert!(built >= 10, "built {built}, refused {refused}");
}
