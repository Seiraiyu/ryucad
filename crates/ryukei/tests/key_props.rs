//! Key independence (design 1170, plan 25.A): each operation family run
//! under several keys by `ryukei_testkit::rekeyed`. A family whose
//! results differ with the key is listed in `KEYED`; one that isn't
//! listed must give one result after renaming.

use ryukei::geom::Rigid;
use ryukei::primitive;
use ryukei_testkit::rekeyed::{Verdict, independent, keys, sweep};

const KEYS: usize = 8;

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
