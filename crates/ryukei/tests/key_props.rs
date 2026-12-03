//! Key independence (design 1170, plan 25.A): each operation family run
//! under several keys by `ryukei_testkit::rekeyed`. A family whose
//! results differ with the key is listed in `KEYED`; one that isn't
//! listed must give one result after renaming.

use ryukei::Error;
use ryukei::blend::blend_with;
use ryukei::boolean::boolean_with;
use ryukei::geom::Rigid;
use ryukei::heal::{HealOptions, heal, heal_with, seamed};
use ryukei::name::Journal;
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei::work::Work;
use ryukei_testkit::Lcg;
use ryukei_testkit::blend_bytes::blend_case;
use ryukei_testkit::boolean_bytes::boolean_case;
use ryukei_testkit::edit_bytes::{edit_case, run};
use ryukei_testkit::heal_bytes::heal_case;
use ryukei_testkit::rekeyed::{Verdict, independent, keys, sweep};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const KEYS: usize = 8;

/// One case of a family: an operation under a key.
type Case = Box<dyn Fn(OpKey) -> Result<(Body, Journal), Error> + Sync>;

/// The families whose results follow their key today (census XIV, plan
/// 25.A): heals, which break ties by name (the same names, the entities
/// in another order or sense). Booleans, blends, deletes and tweaks give
/// one result after renaming on their seeded cases. A family here must
/// still have a case that differs; a family not here must have none.
/// Plan 25.C's neutral keys remove the heals.
const KEYED: &[&str] = &["heal", "heal-seeded"];

/// Sweeps `cases` of `family` and holds it to `KEYED`.
fn family(name: &str, cases: Vec<(String, Case)>) {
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
            let case: Case =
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

/// How long a case may run before it is cancelled (`edit_props`').
const DEADLINE: Duration = Duration::from_secs(120);

/// `f` under a cancel set at [`DEADLINE`] (`edit_props`'): a cancelled
/// case is `Verdict::Stopped`, not counted.
fn within_deadline<T>(f: impl FnOnce(&Work) -> Result<T, Error>) -> Result<T, Error> {
    let flag = AtomicBool::new(false);
    let done = AtomicBool::new(false);
    let start = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::Relaxed) && start.elapsed() < DEADLINE {
                std::thread::sleep(Duration::from_millis(100));
            }
            flag.store(true, Ordering::Relaxed);
        });
        let r = f(&Work::unlimited().with_cancel(&flag));
        done.store(true, Ordering::Relaxed);
        r
    })
}

fn seeded(seed: u64, n: usize) -> Vec<u8> {
    let mut g = Lcg::new(seed);
    (0..n).map(|_| (g.next_u64() >> 56) as u8).collect()
}

/// `count` seeded cases of `make`, labelled by seed.
fn seeds(count: u64, make: impl Fn(&[u8]) -> Option<Case>) -> Vec<(String, Case)> {
    (0..count)
        .filter_map(|s| make(&seeded(0x25a00 + s, 96)).map(|c| (format!("seed {s}"), c)))
        .collect()
}

/// Seeded heals, booleans, blends, deletes and tweaks (the fuzz targets'
/// cases), each under eight keys.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build: full.yml runs it in release"
)]
fn operations_are_key_independent() {
    family(
        "heal-seeded",
        seeds(64, |d| {
            let c = heal_case(d)?;
            Some(Box::new(move |k| {
                within_deadline(|w| heal_with(k, &c.shape, &HealOptions::default(), w))
                    .map(|x| (x.0, x.1))
            }))
        }),
    );
    family(
        "boolean",
        seeds(64, |d| {
            let c = boolean_case(d)?;
            Some(Box::new(move |k| {
                within_deadline(|w| boolean_with(k, c.op, &c.target, &c.tools(), w))
            }))
        }),
    );
    family(
        "blend",
        seeds(64, |d| {
            let c = blend_case(d)?;
            Some(Box::new(move |k| {
                within_deadline(|w| blend_with(k, &c.body, &c.blends, w))
            }))
        }),
    );
    for kind in ["delete", "tweak"] {
        family(
            kind,
            seeds(48, |d| {
                let c = edit_case(d)?;
                let is_delete = c.op.kind().starts_with("delete");
                ((kind == "delete") == is_delete)
                    .then(|| Box::new(move |k| within_deadline(|w| run(&c, k, w))) as Case)
            }),
        );
    }
}
