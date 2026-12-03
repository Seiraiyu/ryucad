//! Key independence (design 1170, plan 25.A): each operation family run
//! under several keys by `ryukei_testkit::rekeyed`. A family whose
//! results differ with the key is listed in `KEYED`; one that isn't
//! listed must give one result after renaming.

use ryukei::Error;
use ryukei::geom::Rigid;
use ryukei::heal::{HealOptions, heal, seamed};
use ryukei::name::Journal;
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei_testkit::rekeyed::{Verdict, independent, keys, sweep};

const KEYS: usize = 8;

/// The families whose results follow their key today (census XIV, plan
/// 25.A). A family here must still have a case that differs; a family
/// not here must have none. Plan 25.C removes heals, deletes and tweaks.
const KEYED: &[&str] = &["heal"];

/// Sweeps `cases` of `family` and holds it to `KEYED`.
fn family(
    name: &str,
    cases: Vec<(
        String,
        Box<dyn Fn(OpKey) -> Result<(Body, Journal), Error> + Sync>,
    )>,
) {
    let ks = keys(KEYS);
    let mut keyed = Vec::new();
    for (label, case) in &cases {
        let verdicts = sweep(&ks, case);
        if !independent(&verdicts) {
            println!("{name} {label}: {verdicts:?}");
            keyed.push(label.clone());
        }
    }
    println!("{name}: {} of {} cases keyed", keyed.len(), cases.len());
    if KEYED.contains(&name) {
        assert!(
            !keyed.is_empty(),
            "{name} is key-independent now: remove it from KEYED"
        );
    } else {
        assert!(keyed.is_empty(), "{name} follows its key in {keyed:?}");
    }
}

fn tilted() -> Rigid {
    use ryukei::geom::Vector3;
    Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7)
}

/// The five primitives under a fixed key: what heals and edits start from.
fn solids() -> Vec<(&'static str, Body)> {
    let (k, t) = (OpKey(1), tilted());
    vec![
        ("block", primitive::block(k, 1.0, 2.0, 3.0, &t).unwrap().0),
        ("cylinder", primitive::cylinder(k, 1.0, 2.0, &t).unwrap().0),
        ("cone", primitive::cone(k, 1.0, 2.0, &t).unwrap().0),
        ("sphere", primitive::sphere(k, 1.0, &t).unwrap().0),
        ("torus", primitive::torus(k, 2.0, 0.5, &t).unwrap().0),
    ]
}

#[test]
fn primitives_are_key_independent() {
    let t = tilted();
    family(
        "primitive",
        vec![
            (
                "block".into(),
                Box::new(move |k| primitive::block(k, 1.0, 2.0, 3.0, &t)),
            ),
            (
                "cylinder".into(),
                Box::new(move |k| primitive::cylinder(k, 1.0, 2.0, &t)),
            ),
            (
                "cone".into(),
                Box::new(move |k| primitive::cone(k, 1.0, 2.0, &t)),
            ),
            (
                "sphere".into(),
                Box::new(move |k| primitive::sphere(k, 1.0, &t)),
            ),
            (
                "torus".into(),
                Box::new(move |k| primitive::torus(k, 2.0, 0.5, &t)),
            ),
        ],
    );
}

/// Each primitive written seamed (every face its own shell of edges,
/// 1e-7 apart) and healed: the heal sews vertices and edges, which is
/// where its ties are.
#[test]
fn heals_of_seamed_primitives_are_key_independent_or_listed() {
    let cases = solids()
        .into_iter()
        .map(|(label, b)| {
            let s = seamed(&b, 1e-7).unwrap();
            let case: Box<dyn Fn(OpKey) -> Result<(Body, Journal), Error> + Sync> =
                Box::new(move |k| heal(k, &s, &HealOptions::default()).map(|x| (x.0, x.1)));
            (label.to_string(), case)
        })
        .collect();
    family("heal", cases);
}

/// The instrument tells a case whose geometry follows its key: a block
/// one unit longer where the key is odd.
#[test]
fn the_instrument_tells_a_keyed_case() {
    let ks = keys(KEYS);
    assert!(
        ks.iter().any(|k| k.0 & 1 != ks[0].0 & 1),
        "the keys are all of one parity: pick other keys"
    );
    let verdicts = sweep(&ks, |k| {
        primitive::block(k, 1.0 + (k.0 & 1) as f64, 2.0, 3.0, &Rigid::IDENTITY)
    });
    assert!(!independent(&verdicts));
    for (k, v) in ks[1..].iter().zip(&verdicts) {
        let want = if k.0 & 1 == ks[0].0 & 1 {
            Verdict::Same
        } else {
            Verdict::Body {
                names_alike: true,
                unnamed_alike: false,
            }
        };
        assert_eq!(*v, want, "{k:?}");
    }
}

/// A refusal is the same refusal under any key.
#[test]
fn a_refusal_is_the_same_under_any_key() {
    let verdicts = sweep(&keys(KEYS), |k| {
        primitive::block(k, -1.0, 2.0, 3.0, &Rigid::IDENTITY)
    });
    assert!(independent(&verdicts), "{verdicts:?}");
}
