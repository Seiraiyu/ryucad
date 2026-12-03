//! Key sweeps (design 1170): a kernel operation run under several keys,
//! each result renamed to the first key's names, to say whether the key
//! chose anything. An operation is key-independent when every key gives
//! the first key's result bit for bit after renaming.
//!
//! A case is a function of one key. Keys it makes from that key must be
//! made with [`OpKey::from_bytes`] over bytes holding the key's sixteen
//! little-endian bytes, so the renaming follows them
//! ([`ryukei::name::record::Derivations::rekey_key`]).

use ryukei::Error;
use ryukei::name::record::{Derivations, recording};
use ryukei::name::{Journal, Name, OpKey};
use ryukei::topo::Body;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// What a case makes.
pub type Made = Result<(Body, Journal), Error>;

/// One key's result against the first key's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The same body, journal or refusal after renaming.
    Same,
    /// Both built, and the bodies or journals differ. `names_alike`:
    /// the same set of names. `unnamed_alike`: the same topology and
    /// geometry in the same order, names apart.
    Body {
        names_alike: bool,
        unnamed_alike: bool,
    },
    /// One built and one refused, or they refused differently.
    Outcome,
    /// One of the two was cancelled; nothing is said.
    Stopped,
}

/// `n` keys for a sweep, the same on every run.
pub fn keys(n: usize) -> Vec<OpKey> {
    (0..n)
        .map(|i| OpKey::from_bytes(format!("ryukei.rekeyed.{i}").as_bytes()))
        .collect()
}

/// `case` under `key` on a pool of one thread, with every name and key
/// it derived. One thread, because a recording is its thread's alone;
/// a scoped thread, so a caller already inside a pool doesn't run its
/// own pool's tasks while it waits.
pub fn recorded(key: OpKey, case: &(impl Fn(OpKey) -> Made + Sync)) -> (Made, Derivations) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .expect("a pool of one thread");
    std::thread::scope(|s| {
        s.spawn(|| pool.install(|| recording(|| case(key))))
            .join()
            .expect("the case panicked")
    })
}

fn names(b: &Body) -> BTreeSet<Name> {
    b.faces()
        .map(|f| b.face(f).unwrap().name)
        .chain(b.edges().map(|e| b.edge(e).unwrap().name))
        .chain(b.vertices().map(|v| b.vertex(v).unwrap().name))
        .collect()
}

/// An error's `Debug` text with every `Name(<32 hex digits>)` renamed.
fn error_text(e: &Error, map: &impl Fn(Name) -> Name) -> String {
    let text = format!("{e:?}");
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find("Name(") {
        let (head, tail) = rest.split_at(at + 5);
        out.push_str(head);
        let hex = tail.get(..32).and_then(|h| u128::from_str_radix(h, 16).ok());
        match hex {
            Some(x) if tail[32..].starts_with(')') => {
                out.push_str(&format!("{:032x}", map(Name::from_u128(x)).to_u128()));
                rest = &tail[32..];
            }
            _ => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

/// `got`, made under `key` with derivations `d`, against `base`, made
/// under `first`.
pub fn compare(first: OpKey, base: &Made, key: OpKey, got: &Made, d: &Derivations) -> Verdict {
    if matches!(base, Err(Error::Cancelled)) || matches!(got, Err(Error::Cancelled)) {
        return Verdict::Stopped;
    }
    let memo = RefCell::new(BTreeMap::new());
    let map = |n: Name| d.rekey(key, first, n, &mut memo.borrow_mut());
    match (got, base) {
        (Ok((b, j)), Ok((b0, j0))) => {
            let unnamed_alike = b.dump_unnamed() == b0.dump_unnamed();
            let Some(r) = b.renamed(map) else {
                return Verdict::Body {
                    names_alike: false,
                    unnamed_alike,
                };
            };
            if r.dump() == b0.dump() && j.renamed(map) == *j0 {
                Verdict::Same
            } else {
                Verdict::Body {
                    names_alike: names(&r) == names(b0),
                    unnamed_alike,
                }
            }
        }
        (Err(e), Err(e0)) => {
            if error_text(e, &map) == format!("{e0:?}") {
                Verdict::Same
            } else {
                Verdict::Outcome
            }
        }
        _ => Verdict::Outcome,
    }
}

/// `case` under each of `keys`: every key after the first against the
/// first, in order.
pub fn sweep(keys: &[OpKey], case: impl Fn(OpKey) -> Made + Sync) -> Vec<Verdict> {
    let (first, rest) = keys.split_first().expect("a sweep has keys");
    let (base, _) = recorded(*first, &case);
    rest.iter()
        .map(|k| {
            let (got, d) = recorded(*k, &case);
            compare(*first, &base, *k, &got, &d)
        })
        .collect()
}

/// Whether every verdict is [`Verdict::Same`] or [`Verdict::Stopped`].
pub fn independent(verdicts: &[Verdict]) -> bool {
    verdicts
        .iter()
        .all(|v| matches!(v, Verdict::Same | Verdict::Stopped))
}
